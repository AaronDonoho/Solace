import gleam/dynamic
import gleam/list
import gleam/option.{None}
import gleam/string
import gleeunit
import lustre/effect
import lustre/element
import schedule
import sysreview

pub fn main() -> Nil {
  gleeunit.main()
}

pub fn every_kind_starts_chosen_test() {
  let model = offering_every_kind()
  assert model.chosen == sysreview.kinds()
  assert !sysreview.start_disabled(model)
  let page = element.to_string(sysreview.view(model))
  assert string.contains(page, "Run review")
  assert string.contains(page, "Error Logs")
  assert string.contains(page, " Usage")
  assert list.length(string.split(page, "checked")) == 6
}

pub fn unticking_every_kind_disables_the_run_test() {
  let #(one, _) =
    sysreview.update(
      offering_every_kind(),
      sysreview.ToggleKind(sysreview.CodeQuality, False),
    )
  assert one.chosen
    == [
      sysreview.Security,
      sysreview.UserExperience,
      sysreview.ErrorLogs,
      sysreview.Usage,
    ]
  let #(back, _) =
    sysreview.update(one, sysreview.ToggleKind(sysreview.CodeQuality, True))
  assert back.chosen == sysreview.kinds()
  let none =
    list.fold(sysreview.kinds(), offering_every_kind(), fn(model, kind) {
      sysreview.update(model, sysreview.ToggleKind(kind, False)).0
    })
  assert none.chosen == []
  assert sysreview.start_disabled(none)
  assert string.contains(
    element.to_string(sysreview.view(none)),
    "<button class=\"review-start\" disabled>",
  )
  let #(still, _) = sysreview.update(none, sysreview.StartReview)
  assert !still.starting
}

pub fn a_start_names_the_chosen_kinds_test() {
  assert sysreview.start_body([sysreview.Security, sysreview.UserExperience])
    == "{\"kinds\":[\"security\",\"user-experience\"]}"
  assert sysreview.start_body(sysreview.kinds())
    == "{\"kinds\":[\"security\",\"code-quality\",\"user-experience\",\"error-logs\",\"usage\"]}"
  let #(starting, _) =
    sysreview.update(sysreview.initial(), sysreview.StartReview)
  assert starting.starting
  assert sysreview.start_disabled(starting)
  assert string.contains(
    element.to_string(sysreview.view(starting)),
    "Starting…",
  )
}

pub fn a_started_review_is_confirmed_test() {
  let #(starting, _) =
    sysreview.update(sysreview.initial(), sysreview.StartReview)
  let #(started, _) =
    sysreview.update(
      starting,
      sysreview.ReviewStarted(
        "{\"id\":\"r1\",\"state\":\"running\",\"started\":100,\"context\":{\"kinds\":[\"security\",\"code-quality\"],\"version\":null}}",
      ),
    )
  assert !started.starting
  assert started.error == ""
  assert string.contains(
    element.to_string(sysreview.view(started)),
    "A review is running (started "
      <> sysreview.clock(100)
      <> "): Security, Code quality",
  )
  assert sysreview.start_disabled(started)
}

pub fn a_refused_start_shows_why_test() {
  let #(starting, _) =
    sysreview.update(sysreview.initial(), sysreview.StartReview)
  let #(refused, _) =
    sysreview.update(
      starting,
      sysreview.ReviewStarted(
        "{\"code\":\"E7001\",\"message\":\"E7001 x is not a review kind\"}",
      ),
    )
  assert !refused.starting
  assert sysreview.running(refused) == None
  let page = element.to_string(sysreview.view(refused))
  assert string.contains(page, "E7001 x is not a review kind")
  assert !string.contains(page, "A review is running")
}

pub fn the_log_shows_as_markdown_with_task_links_test() {
  let #(shown, _) =
    sysreview.update(sysreview.initial(), sysreview.Select(sysreview.LogTab))
  let #(read, _) =
    sysreview.update(
      shown,
      sysreview.LogLoaded(
        "{\"text\":\"# System reviews\\n\\n## 2026-11-22: Security\\n\\n- Version: 0.2.0\\n- Findings: task:0123456789abcdef\\n\"}",
      ),
    )
  let page = element.to_string(sysreview.view(read))
  assert string.contains(
    page,
    "<button aria-controls=\"panel-log\" aria-selected=\"true\" id=\"tab-log\" role=\"tab\">Log</button>",
  )
  assert string.contains(page, ">System reviews</h")
  assert string.contains(page, ">2026-11-22: Security</h")
  assert string.contains(page, "Version: 0.2.0")
  assert string.contains(
    page,
    "<a href=\"/task/0123456789abcdef\" data-task=\"0123456789abcdef\">task:0123456789abcdef</a>",
  )
  assert !string.contains(page, "# System reviews")
  assert !string.contains(page, "<textarea")
  assert !string.contains(page, "review-start")
}

pub fn an_unreadable_log_says_why_test() {
  let #(shown, _) =
    sysreview.update(sysreview.initial(), sysreview.Select(sysreview.LogTab))
  let #(refused, _) =
    sysreview.update(
      shown,
      sysreview.LogLoaded("{\"message\":\"E7001 no such file\"}"),
    )
  let page = element.to_string(sysreview.view(refused))
  assert string.contains(page, "E7001 no such file")
  assert string.contains(page, "role=\"alert\"")
}

/// A weekly schedule, and a one-off one whose time has passed, as the server lists them.
fn listed_schedules() -> String {
  "[{\"id\":\"a\",\"kinds\":[\"security\",\"code-quality\"],\"repeat\":\"weekly\",\"time\":\"09:00\",\"weekday\":1,\"next\":1800000000},"
  <> "{\"id\":\"b\",\"kinds\":[\"user-experience\"],\"repeat\":\"once\",\"time\":\"10:00\",\"date\":\"2026-12-01\",\"next\":null}]"
}

pub fn schedules_list_in_their_tab_test() {
  assert list.map(sysreview.tabs(), sysreview.tab_label)
    == ["Run review", "Schedules", "Reviews", "Log"]
  let #(shown, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.Select(sysreview.SchedulesTab),
    )
  let #(listed, _) =
    sysreview.update(shown, sysreview.SchedulesLoaded(listed_schedules()))
  let page = element.to_string(sysreview.view(listed))
  assert string.contains(page, "Add schedule")
  assert string.contains(
    page,
    "<th>Kinds</th><th>Repeats</th><th>Next run</th>",
  )
  assert string.contains(page, "Security, Code quality")
  assert string.contains(
    page,
    "<td>Weekly, Mondays 09:00</td><td>"
      <> sysreview.clock(1_800_000_000)
      <> "</td>",
  )
  assert string.contains(page, "<td>Once, 2026-12-01 10:00</td><td>None</td>")
  let #(empty, _) = sysreview.update(shown, sysreview.SchedulesLoaded("[]"))
  assert string.contains(
    element.to_string(sysreview.view(empty)),
    "No schedules yet.",
  )
  let #(refused, _) =
    sysreview.update(
      shown,
      sysreview.SchedulesLoaded("{\"message\":\"E7001 unknown route\"}"),
    )
  assert string.contains(
    element.to_string(sysreview.view(refused)),
    "E7001 unknown route",
  )
}

pub fn an_added_schedule_is_listed_once_saved_test() {
  let #(adding, _) =
    sysreview.update(offering_every_kind(), sysreview.AddSchedule)
  let form = element.to_string(sysreview.view(adding))
  assert string.contains(form, "role=\"alertdialog\"")
  assert string.contains(form, "Once on a date")
  assert string.contains(form, "value=\"error-logs\"")
  assert string.contains(form, "value=\"usage\"")
  assert !string.contains(form, "Delete")
  let #(weekly, _) = sysreview.update(adding, sysreview.EditRepeat("weekly"))
  let #(wednesday, _) = sysreview.update(weekly, sysreview.EditWeekday("3"))
  let #(timed, _) = sysreview.update(wednesday, sysreview.EditTime("17:45"))
  let assert option.Some(s) = timed.editing
  assert schedule.repeat_text(s) == "Weekly, Wednesdays 17:45"
  assert string.contains(element.to_string(sysreview.view(timed)), "Wednesday")
  let #(saving, _) = sysreview.update(timed, sysreview.SaveSchedule)
  assert saving.saving
  assert sysreview.save_disabled(saving)
  let #(saved, _) =
    sysreview.update(
      saving,
      sysreview.ScheduleSaved(saving.opened, listed_schedules()),
    )
  assert saved.editing == option.None
  assert !saved.saving
  let assert option.Some(all) = saved.schedules
  assert list.length(all) == 2
}

pub fn a_schedule_needs_a_kind_and_a_date_to_save_test() {
  let #(adding, _) =
    sysreview.update(sysreview.initial(), sysreview.AddSchedule)
  assert !sysreview.save_disabled(adding)
  let none =
    list.fold(sysreview.kinds(), adding, fn(model, kind) {
      sysreview.update(model, sysreview.EditKind(kind, False)).0
    })
  assert sysreview.save_disabled(none)
  assert string.contains(
    element.to_string(sysreview.view(none)),
    "<button class=\"schedule-save\" disabled>",
  )
  let #(still, _) = sysreview.update(none, sysreview.SaveSchedule)
  assert !still.saving
  let #(one, _) =
    sysreview.update(none, sysreview.EditKind(sysreview.CodeQuality, True))
  let #(once, _) = sysreview.update(one, sysreview.EditRepeat("once"))
  assert sysreview.save_disabled(once)
  let #(dated, _) = sysreview.update(once, sysreview.EditDate("2026-12-01"))
  assert !sysreview.save_disabled(dated)
  let assert option.Some(s) = dated.editing
  assert s.kinds == ["code-quality"]
}

pub fn a_clicked_schedule_opens_to_change_or_delete_test() {
  let #(listed, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.SchedulesLoaded(listed_schedules()),
    )
  let #(open, _) = sysreview.update(listed, sysreview.EditSchedule("b"))
  let form = element.to_string(sysreview.view(open))
  assert string.contains(form, "value=\"2026-12-01\"")
  assert string.contains(form, "value=\"10:00\"")
  assert string.contains(form, "Delete")
  let #(changed, _) = sysreview.update(open, sysreview.EditDate("2027-01-04"))
  let #(saving, _) = sysreview.update(changed, sysreview.SaveSchedule)
  let #(refused, _) =
    sysreview.update(
      saving,
      sysreview.ScheduleSaved(
        saving.opened,
        "{\"message\":\"E7001 that date and time has passed; choose a later one\"}",
      ),
    )
  assert !refused.saving
  assert string.contains(
    element.to_string(sysreview.view(refused)),
    "that date and time has passed",
  )
  let #(deleting, _) = sysreview.update(refused, sysreview.DeleteSchedule)
  assert deleting.saving
  let #(closed, _) = sysreview.update(refused, sysreview.CloseSchedule)
  assert closed.editing == option.None
  assert !string.contains(
    element.to_string(sysreview.view(closed)),
    "alertdialog",
  )
}

/// A weekly review missed and unread, and a one-off one already read, as the server lists them.
fn missed_reviews() -> String {
  "[{\"schedule\":\"a\",\"kinds\":[\"security\",\"code-quality\"],\"repeat\":\"weekly\",\"due\":1795424400,\"read\":false},"
  <> "{\"schedule\":\"b\",\"kinds\":[\"user-experience\"],\"repeat\":\"once\",\"due\":1795424400,\"read\":true}]"
}

pub fn a_missed_review_shows_above_the_tabs_until_answered_test() {
  assert !string.contains(
    element.to_string(sysreview.view(sysreview.initial())),
    "class=\"missed-reviews\"",
  )
  let #(heard, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.MissedHeard("{\"missedReviews\":" <> missed_reviews() <> "}"),
    )
  let page = element.to_string(sysreview.view(heard))
  assert string.contains(page, "Weekly security, code quality review was due ")
  assert string.contains(page, "Scheduled user experience review was due ")
  assert string.contains(page, "and didn&#39;t run.")
  assert list.length(string.split(page, "Run now")) == 3
  assert list.length(string.split(page, "Skip")) == 3
  let assert [banner, tabs] = string.split(page, "role=\"tablist\"")
  assert string.contains(banner, "class=\"missed-reviews\"")
  assert !string.contains(tabs, "class=\"missed-reviews\"")
  let #(refused, _) =
    sysreview.update(
      heard,
      sysreview.MissedAnswered(
        "{\"message\":\"E7023 no missed review for schedule a\"}",
      ),
    )
  assert refused.missed == heard.missed
  assert string.contains(
    element.to_string(sysreview.view(refused)),
    "no missed review for schedule a",
  )
  let #(answered, _) = sysreview.update(refused, sysreview.MissedAnswered("[]"))
  assert answered.missed == []
  assert !string.contains(
    element.to_string(sysreview.view(answered)),
    "class=\"missed-reviews\"",
  )
}

pub fn showing_the_page_keeps_its_missed_reviews_test() {
  let #(heard, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.MissedHeard("{\"missedReviews\":" <> missed_reviews() <> "}"),
    )
  let #(shown, _) = sysreview.update(heard, sysreview.Shown(True))
  assert shown.shown
  assert list.length(shown.missed) == 2
  let #(hidden, _) = sysreview.update(shown, sysreview.Shown(False))
  assert !hidden.shown
  assert sysreview.missed_path("a", "run") == "/system-reviews/missed/a/run"
}

pub fn a_refused_listing_replaces_the_schedules_test() {
  let #(shown, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.Select(sysreview.SchedulesTab),
    )
  let #(listed, _) =
    sysreview.update(shown, sysreview.SchedulesLoaded(listed_schedules()))
  let #(refused, _) =
    sysreview.update(
      listed,
      sysreview.SchedulesLoaded(
        "{\"message\":\"E7030 the review schedules file is unreadable; it was left as it is\"}",
      ),
    )
  let page = element.to_string(sysreview.view(refused))
  assert string.contains(page, "E7030 the review schedules file is unreadable")
  assert !string.contains(page, "<th>Kinds</th>")
  assert !string.contains(page, "Weekly, Mondays 09:00")
}

pub fn a_save_reply_leaves_a_form_opened_since_open_test() {
  let #(listed, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.SchedulesLoaded(listed_schedules()),
    )
  let #(open, _) = sysreview.update(listed, sysreview.EditSchedule("a"))
  let #(saving, _) = sysreview.update(open, sysreview.SaveSchedule)
  let #(closed, _) = sysreview.update(saving, sysreview.CloseSchedule)
  let #(other, _) = sysreview.update(closed, sysreview.EditSchedule("b"))
  let #(edited, _) = sysreview.update(other, sysreview.EditDate("2027-01-04"))
  let #(refused, _) =
    sysreview.update(
      edited,
      sysreview.ScheduleSaved(saving.opened, "{\"message\":\"E7001 late\"}"),
    )
  assert refused.edit_error == ""
  let #(saved, _) =
    sysreview.update(refused, sysreview.ScheduleSaved(saving.opened, "[]"))
  let assert option.Some(s) = saved.editing
  assert s.id == "b"
  assert s.date == "2027-01-04"
  assert saved.schedules == option.Some([])
  let #(again, _) = sysreview.update(saved, sysreview.CloseSchedule)
  let #(adding, _) = sysreview.update(again, sysreview.AddSchedule)
  let #(after, _) =
    sysreview.update(adding, sysreview.ScheduleSaved(saving.opened, "[]"))
  assert after.editing == adding.editing
}

pub fn run_now_and_skip_wait_for_their_reply_test() {
  let #(heard, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.MissedHeard("{\"missedReviews\":" <> missed_reviews() <> "}"),
    )
  assert !string.contains(
    element.to_string(sysreview.view(heard)),
    "<button disabled>",
  )
  let #(running, sent) = sysreview.update(heard, sysreview.RunMissed("a"))
  assert sent != effect.none()
  assert running.answering
  let page = element.to_string(sysreview.view(running))
  assert string.contains(page, "<button disabled>Run now</button>")
  assert string.contains(page, "<button disabled>Skip</button>")
  let #(again, resent) = sysreview.update(running, sysreview.RunMissed("a"))
  assert resent == effect.none()
  assert again == running
  let #(skipped, skip_sent) =
    sysreview.update(running, sysreview.SkipMissed("a"))
  assert skip_sent == effect.none()
  assert skipped == running
  let #(read, _) =
    sysreview.update(running, sysreview.MissedRead(missed_reviews()))
  assert read.answering
  let #(answered, _) = sysreview.update(read, sysreview.MissedAnswered("[]"))
  assert !answered.answering
  let #(refused, _) =
    sysreview.update(
      running,
      sysreview.MissedAnswered("{\"message\":\"E7023 no missed review\"}"),
    )
  assert !refused.answering
}

pub fn an_error_reply_reads_as_a_refusal_test() {
  assert sysreview.reply_text(200, "[]") == "[]"
  assert sysreview.reply_text(500, "") == "{\"message\":\"HTTP 500\"}"
  assert sysreview.reply_text(500, "[]") == "{\"message\":\"HTTP 500\"}"
  assert sysreview.reply_text(404, "{\"message\":\"\"}")
    == "{\"message\":\"HTTP 404\"}"
  assert sysreview.reply_text(400, "{\"message\":\"E7001 late\"}")
    == "{\"message\":\"E7001 late\"}"
  assert sysreview.reply_text(0, "{\"message\":\"TypeError: offline\"}")
    == "{\"message\":\"TypeError: offline\"}"
  let #(open, _) = sysreview.update(sysreview.initial(), sysreview.AddSchedule)
  let #(saving, _) = sysreview.update(open, sysreview.SaveSchedule)
  let #(refused, _) =
    sysreview.update(
      saving,
      sysreview.ScheduleSaved(saving.opened, sysreview.reply_text(500, "")),
    )
  assert !refused.saving
  assert refused.editing == open.editing
  assert string.contains(element.to_string(sysreview.view(refused)), "HTTP 500")
}

pub fn a_monthly_schedule_picks_its_day_of_the_month_test() {
  let #(adding, _) =
    sysreview.update(sysreview.initial(), sysreview.AddSchedule)
  let #(monthly, _) = sysreview.update(adding, sysreview.EditRepeat("monthly"))
  let form = element.to_string(sysreview.view(monthly))
  assert string.contains(form, "Day of the month")
  assert string.contains(form, "name=\"day\"")
  let #(fifteenth, _) = sysreview.update(monthly, sysreview.EditDay("15"))
  let #(kept, _) = sysreview.update(fifteenth, sysreview.EditDay("x"))
  let assert option.Some(s) = kept.editing
  assert s.day == 15
  assert schedule.repeat_text(s) == "Monthly, day 15, 09:00"
}

pub fn showing_the_page_reads_its_missed_reviews_test() {
  let #(heard, attention) =
    sysreview.update(
      sysreview.initial(),
      sysreview.MissedHeard("{\"missedReviews\":" <> missed_reviews() <> "}"),
    )
  assert attention != effect.none()
  let #(_, read) = sysreview.update(heard, sysreview.Shown(True))
  assert read != effect.none()
  let #(all_read, _) =
    sysreview.update(
      heard,
      sysreview.MissedRead(string.replace(
        missed_reviews(),
        "\"read\":false",
        "\"read\":true",
      )),
    )
  let #(_, nothing) = sysreview.update(all_read, sysreview.Shown(True))
  assert nothing == effect.none()
}

/// A review as the server lists it, with its `state`, `outcome`, `reason` and `ended` as JSON.
fn review_json(
  id: String,
  state: String,
  outcome: String,
  reason: String,
  ended: String,
) -> String {
  "{\"id\":\""
  <> id
  <> "\",\"state\":\""
  <> state
  <> "\",\"outcome\":"
  <> outcome
  <> ",\"reason\":"
  <> reason
  <> ",\"started\":100,\"ended\":"
  <> ended
  <> ",\"kinds\":[\"security\",\"code-quality\"],\"version\":null,\"findings\":[],\"read\":false}"
}

/// The page once its event stream lists `reviews`.
fn heard(model: sysreview.Model, reviews: List(String)) -> sysreview.Model {
  sysreview.update(
    model,
    sysreview.ReviewsHeard(
      "{\"systemReviews\":[" <> string.join(reviews, ",") <> "]}",
    ),
  ).0
}

pub fn a_running_review_shows_and_disables_the_run_until_it_ends_test() {
  let running =
    heard(sysreview.initial(), [
      review_json("r1", "running", "null", "null", "null"),
    ])
  let page = element.to_string(sysreview.view(running))
  assert string.contains(
    page,
    "A review is running (started "
      <> sysreview.clock(100)
      <> "): Security, Code quality",
  )
  assert string.contains(page, "<button class=\"review-start\" disabled>")
  let #(refused, _) =
    sysreview.update(
      running,
      sysreview.ReviewStarted(
        "{\"message\":\"E7003 a system review is already running\"}",
      ),
    )
  assert string.contains(
    element.to_string(sysreview.view(refused)),
    "E7003 a system review is already running",
  )
  let ended =
    heard(refused, [review_json("r1", "ended", "\"finished\"", "null", "150")])
  let page = element.to_string(sysreview.view(ended))
  assert !string.contains(page, "A review is running")
  assert !string.contains(page, "already running")
  assert !sysreview.start_disabled(ended)
}

pub fn a_review_that_ended_before_its_start_reply_stays_ended_test() {
  let #(starting, _) =
    sysreview.update(sysreview.initial(), sysreview.StartReview)
  let ended =
    heard(starting, [
      review_json("r1", "ended", "\"failed\"", "\"Signed out.\"", "150"),
    ])
  let #(replied, _) =
    sysreview.update(
      ended,
      sysreview.ReviewStarted(
        "{\"id\":\"r1\",\"started\":100,\"context\":{\"kinds\":[\"security\"],\"version\":null}}",
      ),
    )
  assert sysreview.running(replied) == None
  assert !sysreview.start_disabled(replied)
}

pub fn each_review_shows_its_state_and_a_failed_one_why_test() {
  let #(shown, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.Select(sysreview.ReviewsTab),
    )
  let listed =
    heard(shown, [
      review_json("r4", "running", "null", "null", "null"),
      review_json("r3", "ended", "\"stopped\"", "\"Restarted.\"", "150"),
      review_json("r2", "ended", "\"failed\"", "\"Signed <out>.\"", "150"),
      review_json("r1", "ended", "\"finished\"", "null", "150"),
    ])
  let page = element.to_string(sysreview.view(listed))
  assert string.contains(page, "</button></td><td></td><td>Running</td>")
  let ended = "<td>" <> sysreview.clock(150) <> "</td><td>"
  list.each(["Stopped", "Failed", "Finished"], fn(state) {
    assert string.contains(page, ended <> state <> "</td>")
  })
  let details = fn(id) {
    let #(open, _) = sysreview.update(listed, sysreview.OpenReview(id))
    element.to_string(sysreview.view(open))
  }
  let failed = details("r2")
  assert string.contains(failed, "<dt>State</dt><dd>Failed</dd>")
  assert string.contains(failed, "<dt>Reason</dt>")
  assert string.contains(failed, "Signed &lt;out&gt;.")
  assert string.contains(details("r3"), "Restarted.")
  assert !string.contains(details("r1"), "<dt>Reason</dt>")
}

pub fn reviews_show_in_a_table_newest_first_test() {
  let #(shown, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.Select(sysreview.ReviewsTab),
    )
  let #(listed, _) =
    sysreview.update(
      shown,
      sysreview.ReviewsLoaded(
        "[{\"id\":\"r2\",\"state\":\"ended\",\"outcome\":\"finished\",\"reason\":null,\"started\":200,\"ended\":260,\"kinds\":[\"security\",\"code-quality\"],\"version\":\"0.2.0\",\"findings\":[\"0123456789abcdef\",\"fedcba9876543210\"],\"read\":true},"
        <> "{\"id\":\"r1\",\"state\":\"ended\",\"outcome\":\"finished\",\"reason\":null,\"started\":100,\"ended\":150,\"kinds\":[\"user-experience\"],\"version\":null,\"findings\":[],\"read\":true}]",
      ),
    )
  let page = element.to_string(sysreview.view(listed))
  assert string.contains(
    page,
    "<button aria-controls=\"panel-reviews\" aria-selected=\"true\" id=\"tab-reviews\" role=\"tab\">Reviews</button>",
  )
  assert string.contains(
    page,
    "<th>Started</th><th>Ended</th><th>State</th><th>Kinds</th><th>Version</th><th>Findings</th>",
  )
  let rows = [
    sysreview.clock(200)
      <> "</button></td><td>"
      <> sysreview.clock(260)
      <> "</td><td>Finished</td><td>Security, Code quality</td><td>0.2.0</td><td>2</td>",
    sysreview.clock(100)
      <> "</button></td><td>"
      <> sysreview.clock(150)
      <> "</td><td>Finished</td><td>User experience</td><td>None named</td><td>0</td>",
  ]
  let assert [newer, older] =
    list.map(rows, fn(row) {
      let assert [before, _] = string.split(page, row)
      string.length(before)
    })
  assert newer < older
  assert !string.contains(page, "review-start")
  assert !string.contains(page, "alertdialog")
  assert !string.contains(page, "class=\"review-details\"")
  assert !string.contains(page, "aria-current=\"true\"")
}

pub fn no_reviews_says_so_test() {
  let #(shown, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.Select(sysreview.ReviewsTab),
    )
  let #(empty, _) = sysreview.update(shown, sysreview.ReviewsLoaded("[]"))
  let page = element.to_string(sysreview.view(empty))
  assert string.contains(page, "No reviews yet.")
  assert !string.contains(page, "<table")
  let #(refused, _) =
    sysreview.update(
      shown,
      sysreview.ReviewsLoaded("{\"message\":\"E7001 unknown route\"}"),
    )
  assert string.contains(
    element.to_string(sysreview.view(refused)),
    "E7001 unknown route",
  )
}

pub fn a_clicked_review_shows_its_details_beside_the_list_test() {
  let #(shown, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.Select(sysreview.ReviewsTab),
    )
  let #(listed, _) =
    sysreview.update(
      shown,
      sysreview.ReviewsLoaded(
        "[{\"id\":\"r2\",\"state\":\"ended\",\"outcome\":\"finished\",\"reason\":null,\"started\":200,\"ended\":260,\"kinds\":[\"security\"],\"version\":\"0.2.0\",\"findings\":[\"0123456789abcdef\"],\"read\":true},"
        <> "{\"id\":\"r1\",\"state\":\"ended\",\"outcome\":\"finished\",\"reason\":null,\"started\":100,\"ended\":150,\"kinds\":[\"user-experience\"],\"version\":null,\"findings\":[],\"read\":true}]",
      ),
    )
  let marked = fn(started) {
    "<tr aria-current=\"true\"><td><button class=\"review-open\">"
    <> sysreview.clock(started)
    <> "</button>"
  }
  let #(open, _) = sysreview.update(listed, sysreview.OpenReview("r2"))
  let page = element.to_string(sysreview.view(open))
  assert !string.contains(page, "alertdialog")
  assert string.contains(page, marked(200))
  assert !string.contains(page, marked(100))
  assert list.length(string.split(page, "class=\"review-open\"")) == 3
  assert string.contains(
    page,
    "<dt>Started</dt><dd>" <> sysreview.clock(200) <> "</dd>",
  )
  assert string.contains(
    page,
    "<dt>Ended</dt><dd>" <> sysreview.clock(260) <> "</dd>",
  )
  assert string.contains(page, "<dt>Kinds</dt><dd>Security</dd>")
  assert string.contains(page, "<dt>Version</dt><dd>0.2.0</dd>")
  assert string.contains(
    page,
    "<a data-task=\"0123456789abcdef\" href=\"/task/0123456789abcdef\">task:0123456789abcdef</a>",
  )
  let #(other, _) = sysreview.update(open, sysreview.OpenReview("r1"))
  let page = element.to_string(sysreview.view(other))
  assert string.contains(page, marked(100))
  assert !string.contains(page, marked(200))
  assert string.contains(page, "<dt>Version</dt><dd>None named</dd>")
  assert string.contains(page, "<dt>Findings</dt><dd>None</dd>")
  assert !string.contains(page, "task:0123456789abcdef")
}

pub fn the_review_that_ended_last_shows_on_the_run_tab_test() {
  let first =
    heard(sysreview.initial(), [
      review_json("r1", "running", "null", "null", "null"),
    ])
  assert !string.contains(
    element.to_string(sysreview.view(first)),
    "Latest results",
  )
  let finished =
    review_json("r1", "ended", "\"finished\"", "null", "150")
    |> string.replace("\"findings\":[]", "\"findings\":[\"0123456789abcdef\"]")
  let page = element.to_string(sysreview.view(heard(first, [finished])))
  assert string.contains(page, "<h2>Latest results</h2>")
  assert string.contains(page, "<dt>State</dt><dd>Finished</dd>")
  assert string.contains(page, "href=\"/task/0123456789abcdef\"")
  let page =
    heard(first, [
      review_json("r2", "running", "null", "null", "null"),
      finished,
    ])
    |> sysreview.view
    |> element.to_string
  assert string.contains(page, "A review is running")
  assert string.contains(page, "href=\"/task/0123456789abcdef\"")
  let page =
    heard(first, [
      review_json("r3", "ended", "\"finished\"", "null", "140"),
      review_json("r2", "ended", "\"failed\"", "\"Signed out.\"", "160"),
      finished,
    ])
    |> sysreview.view
    |> element.to_string
  assert string.contains(page, "<dt>State</dt><dd>Failed</dd>")
  assert string.contains(page, "Signed out.")
  assert !string.contains(page, "href=\"/task/0123456789abcdef\"")
}

@external(javascript, "./effects.mjs", "recorded")
fn recorded(run: fn(fn(String) -> Nil) -> Nil) -> String

/// What an effect does, one per line: the requests it sends and the events it emits.
fn performed(fx: effect.Effect(sysreview.Msg)) -> String {
  use log <- recorded
  effect.perform(
    fx,
    fn(_) { Nil },
    fn(name, _) { log("emit " <> name) },
    fn(_) { Nil },
    fn() { dynamic.nil() },
    fn(_, _) { Nil },
    fn(_, _) { Nil },
    fn(_) { Nil },
  )
}

/// The page, and what it does, once its event stream lists `review` alone.
fn hears(model: sysreview.Model, review: String) -> #(sysreview.Model, String) {
  let #(model, fx) =
    sysreview.update(
      model,
      sysreview.ReviewsHeard("{\"systemReviews\":[" <> review <> "]}"),
    )
  #(model, performed(fx))
}

pub fn a_review_that_ends_while_the_page_is_hidden_asks_for_attention_once_test() {
  let running = review_json("r1", "running", "null", "null", "null")
  let ended = review_json("r1", "ended", "\"failed\"", "null", "150")
  let #(model, nothing) = hears(sysreview.initial(), running)
  assert nothing == ""
  let #(model, asked) = hears(model, ended)
  assert asked == "emit attention"
  let #(model, again) = hears(model, ended)
  assert again == ""
  let #(model, shown) = sysreview.update(model, sysreview.Shown(True))
  assert performed(shown) == "POST /system-reviews/read"
  let read = string.replace(ended, "\"read\":false", "\"read\":true")
  let #(model, nothing) = hears(model, read)
  assert nothing == ""
  let #(model, hidden) = sysreview.update(model, sysreview.Shown(False))
  assert performed(hidden) == ""
  assert hears(model, read).1 == ""
}

pub fn a_reload_asks_again_only_for_an_unread_review_test() {
  let unread = review_json("r1", "ended", "\"finished\"", "null", "150")
  let read = string.replace(unread, "\"read\":false", "\"read\":true")
  assert hears(sysreview.initial(), unread).1 == "emit attention"
  assert hears(sysreview.initial(), read).1 == ""
}

pub fn a_review_that_ends_while_the_page_shows_is_read_test() {
  let #(shown, _) = sysreview.update(sysreview.initial(), sysreview.Shown(True))
  let #(running, _) =
    hears(shown, review_json("r1", "running", "null", "null", "null"))
  let ended = review_json("r1", "ended", "\"finished\"", "null", "150")
  let #(model, read) = hears(running, ended)
  assert read == "POST /system-reviews/read"
  let #(hidden, nothing) = sysreview.update(model, sysreview.Shown(False))
  assert performed(nothing) == ""
  assert hears(hidden, ended).1 == ""
}

pub fn a_late_list_leaves_the_one_heard_test() {
  let ended = review_json("r1", "ended", "\"finished\"", "null", "150")
  let running = review_json("r1", "running", "null", "null", "null")
  let #(model, _) = hears(sysreview.initial(), ended)
  let #(late, _) =
    sysreview.update(model, sysreview.ReviewsLoaded("[" <> running <> "]"))
  assert sysreview.running(late) == None
  assert !sysreview.start_disabled(late)
  assert hears(late, ended).1 == ""
}

/// The window scrolls the page under the shell's 56px menu, zoomed by the font scale.
pub fn the_open_reviews_details_stay_below_the_menu_test() {
  let page = element.to_string(sysreview.view(sysreview.initial()))
  assert string.contains(
    page,
    "{position:sticky;top:calc(56px + var(--space-6));max-height:calc(100dvh / var(--font-scale,1) - 56px - 2*var(--space-6));overflow:auto}",
  )
  assert string.contains(
    page,
    ".reviews>.review-details{position:static;max-height:none}",
  )
}

/// The page once the server says the project offers every kind.
fn offering_every_kind() -> sysreview.Model {
  sysreview.update(
    sysreview.initial(),
    sysreview.KindsLoaded(
      "[\"security\",\"code-quality\",\"user-experience\",\"error-logs\",\"usage\"]",
    ),
  ).0
}

pub fn a_project_without_usage_shows_the_other_kinds_test() {
  assert performed(sysreview.init(Nil).1) == "GET /system-reviews/kinds"
  let four = [
    sysreview.Security,
    sysreview.CodeQuality,
    sysreview.UserExperience,
    sysreview.ErrorLogs,
  ]
  use reply <- list.each([
    "[\"security\",\"code-quality\",\"user-experience\",\"error-logs\"]",
    "{\"message\":\"E7001 unknown route\"}",
  ])
  let #(model, _) =
    sysreview.update(sysreview.initial(), sysreview.KindsLoaded(reply))
  assert model.chosen == four
  let page = element.to_string(sysreview.view(model))
  assert !string.contains(page, "value=\"usage\"")
  assert list.length(string.split(page, "checked")) == 5
  let #(adding, _) = sysreview.update(model, sysreview.AddSchedule)
  let assert option.Some(s) = adding.editing
  assert s.kinds
    == ["security", "code-quality", "user-experience", "error-logs"]
  assert !string.contains(
    element.to_string(sysreview.view(adding)),
    "value=\"usage\"",
  )
}

pub fn a_late_kinds_reply_keeps_the_ticks_test() {
  let #(unticked, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.ToggleKind(sysreview.CodeQuality, False),
    )
  let #(model, _) =
    sysreview.update(
      unticked,
      sysreview.KindsLoaded(
        "[\"security\",\"code-quality\",\"user-experience\",\"error-logs\",\"usage\"]",
      ),
    )
  assert model.chosen
    == [
      sysreview.Security,
      sysreview.UserExperience,
      sysreview.ErrorLogs,
      sysreview.Usage,
    ]
}

pub fn a_schedule_of_a_kind_no_longer_offered_can_drop_it_test() {
  let #(listed, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.SchedulesLoaded(
        "[{\"id\":\"a\",\"kinds\":[\"security\",\"usage\"],\"repeat\":\"daily\",\"time\":\"09:00\",\"next\":1800000000}]",
      ),
    )
  let #(open, _) = sysreview.update(listed, sysreview.EditSchedule("a"))
  assert string.contains(
    element.to_string(sysreview.view(open)),
    "value=\"usage\"",
  )
  let #(dropped, _) =
    sysreview.update(open, sysreview.EditKind(sysreview.Usage, False))
  let assert option.Some(s) = dropped.editing
  assert s.kinds == ["security"]
}

pub fn a_review_that_could_not_start_says_why_test() {
  let #(heard, _) =
    sysreview.update(
      sysreview.initial(),
      sysreview.MissedHeard(
        "{\"missedReviews\":[{\"schedule\":\"a\",\"kinds\":[\"security\"],\"repeat\":\"weekly\",\"due\":1795424400,\"read\":false,\"reason\":\"E7001 a model is required\"}]}",
      ),
    )
  let page = element.to_string(sysreview.view(heard))
  assert string.contains(page, "Weekly security review was due ")
  assert string.contains(
    page,
    " and couldn&#39;t start: E7001 a model is required.",
  )
  assert !string.contains(page, "didn&#39;t run")
}
