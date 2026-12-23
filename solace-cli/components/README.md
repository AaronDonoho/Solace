# components

Elements shared by Solace's pages: Lustre web components compiled to JavaScript. The board, the shell
(`solace-cli/frontend`) and Strategy depend on this project by path.

## `<solace-task>`

One task's details: Details, Notes, Questions, Runs, Changes and, in a workspace, Scope, with the agent
choice, the note editor and the task's actions. It is `solace_task.gleam`, with its browser helpers in
`src/task_api.mjs` (markdown, editor formatting, image uploads, requests and the event stream).

```html
<solace-task base="/p/web" dir="web" task="<id>" workspace></solace-task>
```

- `base`: the API prefix of the task's project ("" for the root's). The element asks for the task
  (`GET /tasks/{id}`) and its workflow (`GET /workflow`) there, and makes its changes there.
- `dir`: the folder of the project the task is stored in; it picks this project's messages out of a
  workspace's merged stream and anchors the Scope tab.
- `task`: the task's id. `workspace`: show the Scope tab.
- Attributes changed together, such as `task`, `dir` and `base` for a task in another project, make one
  request for the task and one for its workflow, whatever order they are set in.
- The model list comes from `GET /models` and the Scope tab's projects from `GET /projects`.
- The model pick offers only models that can start, each option showing the model by one name, its label
  (`agent_option`, D-150: "Opus 5.5", with no agent name or model string beside it; an alias's label becomes
  the model a run used). `GET /models` lists one entry per Claude family (Opus, Sonnet, Haiku, Fable): the
  family's live exact model, else its alias. A configured model whose id names a family (`claude-opus-local`)
  belongs to it; one whose id names none keeps its own entry. A remembered pick the list no longer shows
  (`remembered`), such as `claude-opus`, becomes its family's entry, and the list is fetched again with the task.
  Under it, `unavailable_view` ("2 more models unavailable") opens the others' reasons; a mark
  (`limit` in the list: a usage limit or an expired sign-in) has the ⟳ button, `POST /models/try-again`,
  whose reply is the list as it is now. With none that can start, `no_agents_view` shows how to install and sign
  in to an agent, unless every model is held: then it says so, lists each reason below, and the ⟳ button
  rechecks every model, clearing the holds a run left except a usage limit whose reset has not come.
  The planning panel uses both; `model_styles` is their look. When the model offers efforts, the
  effort choice is a segmented control of native radios with an inline "Effort" label: one rectangular
  segment per effort in the agent's order, with short labels (Low, Med, High, X-Hi, Max) and the full
  name in `title`. It is one shared control, `solace_task.effort_pick`, with rem-wide segments that do
  not wrap, every segment shading on hover and the chosen one in the menu's ink-and-paper contrast.
  Until an effort is chosen, the model's
  default shows as chosen. It sends `""` for the model's default effort, so the task keeps following it
  (D-149), and the effort name otherwise. `effort_pick_styles` is its look, built from the shared
  small-control declarations.
- `hosted`: the host already follows `/events` and hands the task's messages down in the `live`
  property, so the element opens no stream of its own. Without it, the element follows `{base}/events`.
- `reveal` property, `{tab, id, n}`: show `tab` for task `id` and scroll it into view (a notice's button).

**Actions.** The task's buttons are the workflow's actions for its column (Spec 15 §3). **Back to
planning** (`to_planning`, D-133) brings a task from Assigned, Review or Canceled back to
Planning: it keeps the task's changes and clears approval, as Reassign does, and the server refuses
it while an agent is working. **Back to backlog** shows from Planning only on the Strategy page (the
`strategy` attribute) and never for a task with a feature (D-132, D-133).

**Copy ID**, beside the title, copies the task's reference, `task:<id>` (`solace_task.reference`), and says
Copied for 2 s, or Copy failed when neither the clipboard nor the fallback took it. A later click's label isn't
cleared early by an earlier click's timer. Pasted into any text Solace renders, it is a link to the task (D-98): `markdown` in
`task_api.mjs` draws `task:<id>` and `[label](task:<id>)` as links to `/task/<id>`, which the shell follows.

**Depends on.** When the task's `dependsOn` isn't empty, the Details tab lists each dependency as a link to
`/task/<id>` (D-98), with its title and its column. A dependency not in a final column is marked
unfinished, as on the board (`solace_task.finished`; cancelled counts as finished). It is display only: the
Roadmap tab on Strategy edits dependencies. A dependency may be stored in any project, so the element asks
the root's `GET /tasks/find/{id}` where it is, then `GET {base}/tasks/{id}` there. One that can't be found
shows its id. The line follows a dependency's `{task}` updates under any project, and asks for a dependency
added to `dependsOn`. A host hands those updates down (the board and Strategy do). Without `hosted`, the
element's own `{base}/events` brings only its project's dependencies live; others refresh on a resync.

**Needed by.** The same line names the tasks that depend on this one, asked once from the root's
`GET /tasks/{id}/dependents`, answered `{tasks:[{id,title,column}]}`. The reply is a snapshot taken when
the task opened: a dependent a live event added between the request and the reply stays until an event
says otherwise, and an archived dependent leaves.

**Feature.** When the task names a `feature`, the Details tab shows it above this line, asked once from
the root's `GET /features/find/{id}`; one that can't be found shows its id.

Events to the host: `task-moved` (`{id, dir, base}`: the task now lives in another of its projects)
and `notice` (`{heading, text, id, tab}`, from its own stream only; a host raises its own).

Its styles set no colors: the page's custom properties (`--paper`, `--ink`, ...) reach it from its host,
so the board's dark theme applies. A page that hosts it outside the board defines them.

## Markdown editor

`solace_task.editor` is the markdown editor of every page: the task's description and note box, and
Strategy's vision, features, milestones and plan messages. It is a toolbar and `<solace-md-editor>`
(`src/md_editor.mjs`), CodeMirror 6 in a shadow root of its own, which styles the markdown as it is
written. There is no Write/Preview switch. Headings, **bold**, `code`, code blocks, quotes, list marks,
links and the board's images are drawn as `markdown` in `task_api.mjs` draws them. Their marks (`#`,
`**`, backticks, `>`, a link's `[`…`](url)`, an image's markdown) show on the lines the cursor is on and
hide elsewhere, so the text saved is exactly what was typed.

- An editor takes actions, drawn inside the text area at its bottom right; the text keeps a right inset
  so an action never covers the last line, and no empty band sits below it. The send icon's room is kept
  on every line; an action's words keep their measured width on the last line only, so the other lines
  keep their width. The actions stay on one line, take at most half the composer, and truncate a label
  too wide for it.
  Each action's content is words, or the send icon when empty; it carries its
  accessible name, the message it sends and whether it is disabled. The planning panel gives Send and
  Start the icon, as does the task's note box. The feature, milestone and new-task forms keep **Save**
  or **Create task** on their row below, beside **Cancel**. The task details' Save stands beside its
  editor, as before. A failed note send keeps the editor open with its text; a successful one clears
  and closes it.
- The host sees a text box. It sets the `value` property and hears `md-input` (the text in `detail`), and
  the tools read `selectionStart` / `selectionEnd`. A text set from outside (a tool, an image, a box
  cleared after a send) replaces only the part that differs (`replacement` in `task_api.mjs`), so the
  cursor and undo keep the rest.
- Attributes: `label` (the accessible name), `placeholder`, `data-task` and `data-base` (images).
- Ctrl/Cmd+Enter and Ctrl+F are left to the page. Tab moves focus on.
- Colors come from the page's custom properties. `--md-min-height` (110px) and `--md-max-height`
  (none) size the box; it grows with its text up to the second, then scrolls.
- `solace_task.register` defines the element (`define_editor`), in a browser only. CodeMirror is
  loaded by a dynamic import, so this project's tests never need it. The pages that bundle it, the
  shell (`solace-cli/frontend`) and the board, install the `@codemirror/*` packages.

## Planning panel

`plan_panel` is the panel a page docks beside its content to plan with an agent (D-93 point 7). It starts a run
on the page's context, shows its conversation, proposals and transcript with a message box, and lists the runs
on the same context to reopen. A page supplies `plan_panel.Settings`: the panel's id, the address its runs are
asked for, the message box's editor and draft, and the words it shows. `view` draws it, the draft
helpers keep its message, and `runs_path`/`run_path` name its runs. The Strategy page's `plan_setup` is one such
page.

## Proposal display

`solace_task.proposal_view` shows a strategy run's proposal (D-93, Spec 15 §6) in human terms, for a
page's planning panel: "Create task *Index*", "Change feature *Search*" with *Search* linking
the record, or "Replace the vision", then a line for each record Approve also sets back to `upcoming`,
the question's options until it is answered and the answer after. An edit shows only the fields that
change (D-115): a short one as `old → new`, a record id by its title, and the body as full `Old:` and
`New:` sections in their original order, ignoring the space around lines and blank lines when deciding
what changed, with a toggle showing the new body as Markdown; the vision's text shows the same
sections. A proposal with nothing to change, the vision included, says "No change". A create, and a
proposal saved before `before` was kept, show every field, the body (and the vision's text) as
Markdown. `proposal_decoder` reads
`{kind, id?, fields, base?, reopens?, before?}`; `proposal_styles` is its look, with colors from the
page. `entry_view`, `entry_decoder`, `note_decoder` and `agent_decoder` are public for the same panel.

## Modal dialog

`solace_task.modal` draws a modal dialog: a backdrop over the page with an `alertdialog` box, for a
choice that blocks the page behind it — the Workspace page's remove-project dialog. A page adds
`modal_styles` to its `<style>` and puts its content in `body`; the look takes its colors from the
page's custom properties, `--shadow` among them.

## Checks

```sh
gleam test           # the Gleam tests
gleam build && bun test test/task_api.test.mjs   # the browser helpers and the element's flows
```
