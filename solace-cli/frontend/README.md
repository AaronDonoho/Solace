# Solace frontend

The Lustre shell registers the board, contract view, migration, strategy,
system review, delivery, design and settings components, draws its own Knowledgebase page
(the guide, D-140), and uses modem for menu navigation and `src/history.mjs`
for browser Back and Forward, including Strategy, Delivery and Design tabs,
an open design, a record link's focus and Contract view links.

| Page | Component |
| --- | --- |
| / | solace-board |
| /workspace | solace-migration (the Workspace page, D-146); /migrate lands here |
| /contracts | solace-contracts |
| /system-review | solace-system-review |
| /strategy | solace-strategy |
| /delivery | solace-delivery |
| /design | solace-design |
| /settings | solace-settings |
| /knowledgebase | the shell's own page, `knowledgebase.gleam` (the guide); /guide lands here |
| /p/<dir>/contracts | solace-contracts with base="/p/<dir>" |

Unknown paths fall back to the board. /migration remains the JSON API, and
/projects the projects API.

A Strategy tab change adds `/strategy?tab=<name>` to the history, and Back and
Forward restore that tab in the mounted page. A direct address naming a tab
opens on it; an unknown tab shows Vision. A Design tab change works the same
way at `/design?tab=<name>`, and picking a design adds `design=<id>` beside the
tab; Architecture has no `tab` query, so a design alone is `?design=<id>`.
Reload, Back and Forward restore the tab and the open design. An unknown tab
shows Architecture; a design from the other tab or an unknown one opens
nothing. A Settings tab change works the same way at `/settings?tab=<name>`;
Agents has no query, an unknown tab shows it, and Notifications is
`?tab=notifications`. A Delivery tab change works the same way at
`/delivery?tab=<name>`; Build has no query and an unknown tab shows it.

## Task, feature and milestone links (D-98, D-122)

Markdown on every page draws `task:<id>` and `[label](task:<id>)` as links to
`/task/<id>`, and `feature:<id>`, `milestone:<id>` the same way, to
`/feature/<id>` and `/milestone/<id>`. A plain click on one is followed in-page
by `src/task_link.mjs` (the links live in the pages' shadow roots, where modem
doesn't route). It adds a history entry for the page and focus it opens, even
when that page is already shown; Back and Forward restore the page, its tab and
the focused record. Loading the record's address directly reaches the shell at
that address, which resolves it and replaces the entry with the page it opens,
so no dead entry remains. A click with a modifier key held keeps the browser's
new-tab behavior. For a task the shell asks `GET /tasks/find/{id}`:

- on the board (not archived, in a project): the Board page shows, and
  `<solace-board>` gets the task in its `focus` property, `{dir, id, n}`;
- archived, or with no project of the workspace (D-129): the Strategy page
  shows, and `<solace-strategy>` gets it the same way and opens it on its
  Tasks tab;
- no such task: the page stays, and a toast at the bottom says "Task does not
  exist" for 4 s. A lookup that fails (the network, or another server error)
  says "Couldn't look up the task. Try again." instead, since the task may
  exist.

For a feature or milestone it asks `GET /features/find/{id}` or
`GET /milestones/find/{id}`; a found one opens on the Strategy page, whose
`focus` property names its `kind`: a feature shows on the Features tab, a
milestone on the Roadmap tab, its card scrolled into view and marked. An
unknown one toasts "Feature does not exist" or "Milestone does not exist".

The `focus` property is `{kind, dir, id, n}`; `n` counts the links followed, so
following the same one again is news to the page. A bare link shows its
record's title once the server gives it (kept 30 s), marked `data-bare`;
copying any of these links gives its markdown back, a bare one still bare.
A Contract view link on a lane or a task's Changes tab, and the contract page's
**← Board** link, are followed in-page the same way. The address is added to the
history, so Back and Board keep the board mounted with its open task, details
and editor text.
The menu (Workspace, Strategy, Design, Board, Contracts, System Review, Delivery,
Knowledgebase, Settings) is on every page and highlights the current one; a workspace
project's contract page highlights Contracts. A Strategy or Settings menu link
keeps the tab last shown on that page; the Design menu link keeps its tab but
not the open design. The menu is 56px high, and the contract page fills the
rest of the window (`--contracts-height`). The menu is sticky, always visible
while a page scrolls, above the pages' layers and below the find bar and
toasts. Each app owns its styles and lifecycle.
A page's `attention` event (D-107) flags its menu tab, unless it is the page
shown: the tab flashes (lit without motion under reduced motion) and reads
"(needs attention)" to screen readers until the page is shown. The board,
Strategy, Delivery and Design are open from the start, hidden, so they hear of
what needs attention.
At the menu's right end, `<solace-plan-usage>` (`plan_usage.gleam`) draws a meter
for each signed-in agent program `GET /plan-usage` lists, asked again every 30
seconds: its name and a bar for its `5-hour` limit ("not reported" when that
percentage is unknown), with a second bar below for its `7-day` limit from 80%.
Hover or keyboard focus lists every limit the server gives, with its percentage
and reset countdown. It draws nothing when the server lists no program. A failed
or unreadable reply keeps the last list.
The shell owns the document font, base styles, menu and page-level drag rule.

The theme is chosen on the Settings page (Dark mode). `index.html` applies the
stored choice (`solace-theme`) before first paint and holds every page's dark
colours; registering Settings makes the shell follow a theme chosen in another
window.

The font size is chosen on Settings → Appearance and scales the whole page
(D-262). `index.html` sets `--font-scale` from `solace-font-size` before first
paint and zooms the root by it; a viewport height it sets is divided by
`--font-scale`. Registering Settings makes the shell follow a size chosen in
another window and, in the desktop app, step it with Ctrl + mouse wheel.

The Settings page also turns Gleam and Rust on or off for the whole computer
(D-22); a project of a language turned off shows that on the Workspace page,
while reads still work and changes, checks and tests are refused.

## Build

The frontend's one bundle command is `bun bundle.mjs`, run from
solace-cli/frontend with the sibling board, components, contracts, migration,
strategy, sysreview, delivery, settings and design projects present. It writes `priv/app.js` and
`priv/app.js.fingerprint`; both are committed. The root `bundle` command, this
project's `bundle` and `build-release` commands, and the desktop app's
pre-build command all run it. `build plan` marks the bundle out of date from
that fingerprint, so a fresh clone and a branch switch keep the same answer.

```sh
bun bundle.mjs
```

In Solace, use run bundle. The frontend needs its own
@dagrejs/dagre dependency because the contract view's JavaScript FFI is copied
into the frontend build tree. The `@codemirror/*` packages are there for the
same reason: they are the markdown editor, `<solace-md-editor>`, in
components' `md_editor.mjs`.

## Tests

```sh
gleam test --target javascript
```

Tests cover URL routing (including a contract page's task), custom-element tags
and base attributes, and the current menu link. Component registration and
modem require a browser.

## Server integration

The server task must serve this index.html at /, /workspace, /migrate, /contracts,
/system-review, /strategy, /delivery, /design, /settings, /knowledgebase, /task/<id>, /feature/<id>,
/milestone/<id> and /p/<dir>/contracts, and priv/app.js at /app.js, all on port 3030.

priv/app.js is generated, not source: run `bun bundle.mjs` (or
`cargo tauri build`, which always remakes it) before `cargo build` embeds it. The server must keep
serving the board's fonts at /fonts/sans-400.woff2, /fonts/sans-700.woff2 and
/fonts/mono-400.woff2, redirect /guide to /knowledgebase, and preserve JSON and SSE
routes, including /migration.
Record, Contract view and Board links inside app shadow roots are followed
in-page; other links use browser navigation.

After server integration, check menu navigation and back/forward, direct
loading of each page, and component cleanup when switching apps in a browser.
On Settings, check that Dark mode switches every page, survives a reload, and
that a change in a second tab reaches the first.
In the desktop app, check that Ctrl + mouse wheel steps Font size one size at a
time, stops at 12 and 36, moves the dropdown with it, and that the webview
doesn't zoom as well.

Find in page (D-86) needs a DOM, so check it by hand, in a browser and in the
app (`cargo tauri dev` and the AppImage): Ctrl+F opens the bar, also from a
textarea; typing shows "n of m" and a card title is marked; marks follow lane
and page scrolling and are clipped to the lane; cards still click and drag,
and stay unselectable; Enter/Shift+Enter step and scroll; Esc closes and
clears; a query with no matches clears the marks; a live board update and a
switch between pages re-run the search; collapsing a lane, closing a note,
transcript entry, plan transcript or New body, and a task's details closing
clear their marks and the count.

The markdown editor needs a DOM too. Check it by hand on a task's description
and note box and on Strategy's vision, a feature, a milestone and the plan box:
typing styles headings, bold, code, quotes, lists and links, and their marks
show only on the cursor's lines; each toolbar tool works on a selection and on
none; pasting, dropping and picking an image uploads it once and shows it in
place; undo works; Ctrl+Enter sends in Plan without a new line; Ctrl+F opens
the find bar from the editor; Tab leaves the editor; a screen reader reads its
label; dark mode colours it; the cursor stays put while the board's live
updates arrive; and text can be dragged within the editor.
