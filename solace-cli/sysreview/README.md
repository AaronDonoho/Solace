# Solace system review

The System Review page (`/system-review`), a Lustre element named
`<solace-system-review>`, with four tabs. **Run review** runs a review of the
whole workspace by hand: tick
the review kinds (Security, Code quality, User experience, Error Logs and,
where the project offers it, Usage; all ticked at first) and press **Run
review**. The button is disabled while no kind is ticked, a start is being
sent or a review is running.

The page asks once, when it loads, which kinds the project offers:
`GET /system-reviews/kinds`, an array of kind ids. Usage is offered only where
the top folder's `solace.toml` has `review = true` under `[usage]` (D-270).
Until the reply comes, or when it is a refusal, the page shows the other four.

A start is `POST /system-reviews` with `{"kinds": [...]}`, the kind ids
`security`, `code-quality`, `user-experience`, `error-logs` and `usage`. While a review runs, however
it was started, "A review is running (started <time>): <kinds>" shows under the
controls. One review runs at a time: the server refuses another start. A
refusal shows the server's message. Below, "Latest results" shows the details
of the review that ended last, however it ended or was started; it stays while
another runs.

**Schedules** lists the reviews this computer runs by itself, in a table:
Kinds, Repeats (for example "Weekly, Mondays 09:00") and Next run, "None"
once a one-off time has passed. **Add schedule** opens a form: the kind
checkboxes, Repeats (Daily, Weekly, Monthly or Once on a date), a time, and
the weekday, day of the month or date the repeat needs. Clicking a row opens
the same form filled in, with **Delete**. Save is disabled while no kind is
ticked, no time or (for Once) no date is set, or a save is being sent; a
refusal shows the server's message in the form.

The list is `GET /system-reviews/schedules`, asked each time the tab is shown.
A new schedule is `POST /system-reviews/schedules`, a change is
`PUT /system-reviews/schedules/{id}` and a removal is
`DELETE /system-reviews/schedules/{id}`; each answers with every schedule, an
array of `{"id", "kinds", "repeat", "time", "weekday"?, "day"?, "date"?,
"next"}`. `repeat` is `daily`, `weekly`, `monthly` or `once`; `time` is
`HH:MM` in the computer's local time; `weekday` is 1 (Monday) to 7, `day` 1 to
31 (a shorter month runs on its last day) and `date` `YYYY-MM-DD`; `next` is in
seconds, null once a one-off time has passed. While the app is open, the
server starts each schedule's review when it comes due, as a start from the
Run review tab does. A review that comes due while another runs waits, across
restarts, and starts once that one ends; reviews due together run in turn.

A schedule whose latest due time passed more than ten minutes before the
server saw it, as when the app was closed, has a missed review instead: one
per schedule, its latest missed time. So does one whose review can't start, as
with no default model set; it isn't tried again by itself. Missed reviews show
in a yellow banner above the tabs, "Weekly security review was due <time> and
didn't run.", or "and couldn't start: <reason>." for one that was tried, each
with **Run now**, which starts that review, and **Skip**, which drops it; the
schedule keeps its next time either way. The same banner shows on Delivery
until the notice is read. A notice is read once this page shows (the shell
sets its `shown` attribute to `true`); while the page is hidden, an unread
notice flags its menu tab.

The list is `GET /system-reviews/missed`, and the `missedReviews` event
carries it on every change: an array of `{"schedule", "kinds", "repeat",
"due", "read"}`, `due` in seconds, with a `"reason"` when the review couldn't
start. `POST /system-reviews/missed/read` marks
them all read, and `POST /system-reviews/missed/{schedule}/run` or
`/skip` answers one; each answers with those left. Answering one already
answered is refused, and a review that can't start keeps its notice.

**Reviews** lists the reviews run on this computer, newest first, in a table:
Started, Ended, State, Kinds, Version and Findings (how many). State is
Running, Finished, Failed, or Stopped when a restart of the Solace server cut
the review off. Clicking a row marks it and shows the same details beside the
list (below it in a narrow window), with a link to each finding task and, for a
review that ended unfinished, the reason. The `systemReviews` event carries the
list when the page connects and whenever a review starts, ends or is read;
until it has, showing the tab asks for it with `GET /system-reviews`. It is an
array of `{"id", "state", "outcome", "reason", "started", "ended", "kinds",
"version", "findings", "read"}`. `state` is `ended` once the review
ends, and `outcome` is then `finished`, `failed` or `stopped`; times are in
seconds; `outcome` and `ended` are null while it runs, `version` when none was
named, and `reason` when there is none.

A review that ends while the page is hidden flags its menu tab once. Every
ended review is read once the page shows: `POST /system-reviews/read` marks
them and answers with the list. The mark is kept with the review, so a reload
flags the tab again only for one not yet read.

**Log** shows `SYSTEMREVIEWS.md`, the log only Solace writes (D-265), as
Markdown, each `task:<id>` a link. It is `GET /system-reviews/log`, asked each
time the tab is shown: `{"text"}`; a refusal shows the server's message.

## Tests

```sh
gleam test --target javascript
```

The Gleam tests cover the kind choice, the disabled button, the request body
and both replies, the schedules table, its form for adding, changing and
deleting a schedule and its disabled Save, each repeat's request body, the
reviews table with each state, the open review's details and its empty state,
the running review's line, the latest results, the menu tab's flag, the log as
Markdown and its refusal, and the missed-review banner with its refusal.
