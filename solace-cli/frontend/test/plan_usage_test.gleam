import frontend
import gleam/int
import gleam/list
import gleam/string
import lustre/element
import plan_usage

const now = 1_790_000_000

/// A limit as the server sends it, resetting `left` seconds from now.
fn limit(name: String, percent: String, left: Int) -> String {
  limit_reply(name, percent, int.to_string(now + left))
}

fn limit_reply(name: String, percent: String, resets: String) -> String {
  "{\"name\":\""
  <> name
  <> "\",\"percent\":"
  <> percent
  <> ",\"resets\":"
  <> resets
  <> "}"
}

fn program(label: String, limits: List(String)) -> String {
  "{\"agent\":\""
  <> string.lowercase(label)
  <> "\",\"label\":\""
  <> label
  <> "\",\"limits\":["
  <> string.join(limits, ",")
  <> "]}"
}

fn reply(programs: List(String)) -> String {
  "[" <> string.join(programs, ",") <> "]"
}

fn after(messages: List(plan_usage.Msg)) -> plan_usage.Model {
  let #(model, _) = plan_usage.init(Nil)
  list.fold([plan_usage.Ticked(now), ..messages], model, fn(model, message) {
    plan_usage.update(model, message).0
  })
}

fn page(messages: List(plan_usage.Msg)) -> String {
  element.to_string(plan_usage.view(after(messages)))
}

fn meters(programs: List(String)) -> String {
  page([plan_usage.Loaded(1, reply(programs))])
}

/// The menu's part of the meters, without the details shown on hover.
fn menu_part(page: String) -> String {
  let assert [before, ..] = string.split(page, "<ul")
  before
}

pub fn the_meters_end_the_menu_on_every_page_test() {
  let #(model, _) = frontend.init(Nil)
  list.each(
    [frontend.Board, frontend.Workspace, frontend.Knowledgebase],
    fn(route) {
      let html =
        element.to_string(frontend.view(frontend.Model(..model, route: route)))
      assert string.contains(
        html,
        "Settings</a><solace-plan-usage></solace-plan-usage></nav>",
      )
    },
  )
}

pub fn the_color_follows_the_percentage_test() {
  list.each(
    [
      #("0", "low", "0"),
      #("49", "low", "49"),
      #("49.9", "low", "49"),
      #("50", "medium", "50"),
      #("79", "medium", "79"),
      #("79.9", "medium", "79"),
      #("80", "high", "80"),
      #("100", "high", "100"),
    ],
    fn(expected) {
      let #(percent, color, width) = expected
      let html = meters([program("Alpha", [limit("5-hour", percent, 60)])])
      assert bars(html) == [#(color, width)]
      assert string.contains(html, "<li>5-hour " <> width <> "%")
    },
  )
}

pub fn the_countdown_reads_in_its_two_largest_units_test() {
  list.each(
    [
      #(59, "&lt;1m"),
      #(60, "1m"),
      #(3599, "59m"),
      #(3600, "1h0m"),
      #(8100, "2h15m"),
      #(86_399, "23h59m"),
      #(86_400, "1d0h"),
      #(356_400, "4d3h"),
    ],
    fn(expected) {
      let #(left, text) = expected
      assert string.contains(
        meters([program("Alpha", [limit("5-hour", "62", left)])]),
        "<li>5-hour 62%, resets in " <> text <> "</li>",
      )
    },
  )
}

pub fn the_details_list_every_limit_test() {
  let html =
    meters([
      program("Alpha", [
        limit("5-hour", "62", 8100),
        limit("7-day", "30", 356_400),
        limit("monthly", "null", 8100),
        limit_reply("yearly", "null", "null"),
      ]),
    ])
  assert string.contains(
    html,
    "<li>5-hour 62%, resets in 2h15m</li><li>7-day 30%, resets in 4d3h</li><li>monthly not reported, resets in 2h15m</li><li>yearly not reported</li>",
  )
}

pub fn a_program_with_no_known_percentage_says_not_reported_test() {
  list.each([[], [limit("5-hour", "null", 8100)]], fn(limits) {
    let html = meters([program("Alpha", limits)])
    assert string.contains(menu_part(html), ">not reported<")
    assert !string.contains(html, "class=\"fill")
  })
}

pub fn only_listed_programs_are_drawn_test() {
  let html = meters([program("Alpha", [])])
  assert string.contains(html, ">Alpha<")
  assert !string.contains(html, "Beta")
  assert meters([]) == ""
  assert page([]) == ""
  assert page([plan_usage.Loaded(1, "")]) == ""
  assert page([plan_usage.Loaded(1, "{\"message\":\"no such route\"}")]) == ""
}

pub fn two_programs_show_two_meters_in_the_servers_order_test() {
  let html =
    meters([
      program("Zeta", [limit("5-hour", "20", 60), limit("7-day", "62", 60)]),
      program("Alpha", [limit("5-hour", "55", 60), limit("7-day", "85", 60)]),
    ])
  let assert [_, zeta, alpha] = string.split(html, "class=\"program\"")
  assert string.contains(zeta, ">Zeta<")
  assert bars(zeta) == [#("low", "20")]
  assert string.contains(alpha, ">Alpha<")
  assert bars(alpha) == [#("medium", "55"), #("high", "85")]
}

pub fn a_new_reading_and_the_time_change_the_meter_test() {
  let first =
    plan_usage.Loaded(
      1,
      reply([program("Alpha", [limit("5-hour", "62", 8100)])]),
    )
  let second =
    plan_usage.Loaded(
      2,
      reply([program("Alpha", [limit("5-hour", "81", 8100)])]),
    )
  assert bars(page([first, second])) == [#("high", "81")]
  assert string.contains(
    page([first, plan_usage.Ticked(now + 60)]),
    "resets in 2h14m<",
  )
  let reset = page([first, plan_usage.Ticked(now + 8100)])
  assert string.contains(reset, "<li>5-hour not reported</li>")
  assert !string.contains(reset, "62%")
}

pub fn a_late_or_failed_reply_keeps_the_newest_reading_test() {
  let older =
    plan_usage.Loaded(
      1,
      reply([program("Alpha", [limit("5-hour", "62", 8100)])]),
    )
  let newer =
    plan_usage.Loaded(
      2,
      reply([program("Alpha", [limit("5-hour", "81", 8100)])]),
    )
  assert bars(page([newer, older])) == [#("high", "81")]
  assert bars(page([newer, plan_usage.Loaded(3, "")])) == [#("high", "81")]
}

pub fn each_request_is_numbered_after_the_last_test() {
  let first = after([])
  assert after([plan_usage.Refresh]).asked == first.asked + 1
}

/// The color and width of each bar in the menu, from the top.
fn bars(page: String) -> List(#(String, String)) {
  let assert [_, ..fills] = string.split(menu_part(page), "class=\"fill ")
  list.map(fills, fn(fill) {
    let assert Ok(#(color, rest)) = string.split_once(fill, "\"")
    let assert Ok(#(_, rest)) = string.split_once(rest, "width:")
    let assert Ok(#(width, _)) = string.split_once(rest, "%")
    #(color, width)
  })
}

fn each_program(check: fn(String) -> Nil) -> Nil {
  list.each(["Claude Code", "Codex"], check)
}

pub fn the_5_hour_limit_is_shown_wherever_it_is_listed_test() {
  use label <- each_program
  let short = limit("5-hour", "30", 3600)
  let week = limit("7-day", "62", 8100)
  list.each([[short, week], [week, short]], fn(limits) {
    let html = meters([program(label, limits)])
    assert bars(html) == [#("low", "30")]
    assert string.contains(html, "<li>7-day 62%, resets in 2h15m</li>")
  })
}

pub fn the_7_day_limit_has_a_second_bar_from_80_percent_test() {
  use label <- each_program
  let short = limit("5-hour", "30", 3600)
  list.each(
    [
      #("79", []),
      #("79.9", []),
      #("80", [#("high", "80")]),
      #("100", [#("high", "100")]),
    ],
    fn(expected) {
      let #(percent, second) = expected
      let week = limit("7-day", percent, 356_400)
      list.each([[short, week], [week, short]], fn(limits) {
        assert bars(meters([program(label, limits)]))
          == [#("low", "30"), ..second]
      })
    },
  )
}

pub fn the_7_day_bar_goes_when_its_limit_resets_test() {
  use label <- each_program
  let limits = [limit("5-hour", "30", 8100), limit("7-day", "85", 3600)]
  let loaded = plan_usage.Loaded(1, reply([program(label, limits)]))
  assert bars(page([loaded, plan_usage.Ticked(now + 3599)]))
    == [#("low", "30"), #("high", "85")]
  let reset = page([loaded, plan_usage.Ticked(now + 3600)])
  assert bars(reset) == [#("low", "30")]
  assert string.contains(reset, "<li>7-day not reported</li>")
}

pub fn the_7_day_limit_never_replaces_an_unknown_5_hour_limit_test() {
  use label <- each_program
  list.each(
    [[], [limit("5-hour", "null", 8100)], [limit("5-hour", "62", 0)]],
    fn(short) {
      let with_week = fn(percent) {
        let week = limit("7-day", percent, 8100)
        meters([program(label, [week, ..short])])
      }
      assert bars(with_week("62")) == []
      assert string.contains(menu_part(with_week("62")), ">not reported<")
      assert bars(with_week("85")) == [#("high", "85")]
      let assert Ok(#(above, _)) =
        string.split_once(menu_part(with_week("85")), "class=\"bar\"")
      assert string.contains(above, ">not reported<")
    },
  )
}

pub fn extra_limits_stay_off_the_bars_test() {
  use label <- each_program
  let html =
    meters([
      program(label, [
        limit("7-day opus", "95", 8100),
        limit("Spark 5-hour", "90", 8100),
        limit("5-hour", "30", 8100),
      ]),
    ])
  assert bars(html) == [#("low", "30")]
  assert string.contains(html, "<li>7-day opus 95%, resets in 2h15m</li>")
  assert string.contains(html, "<li>Spark 5-hour 90%, resets in 2h15m</li>")
}

pub fn numbers_and_limit_names_show_only_in_the_details_test() {
  let limits = [limit("5-hour", "62", 8100), limit_reply("7-day", "85", "null")]
  let html = meters([program("Alpha", limits)])
  assert bars(html) == [#("medium", "62"), #("high", "85")]
  list.each(["62%<", "85%<", "2h15m", "5-hour", "7-day"], fn(text) {
    assert !string.contains(menu_part(html), text)
  })
  assert string.contains(
    html,
    "<li>5-hour 62%, resets in 2h15m</li><li>7-day 85%</li>",
  )
}
