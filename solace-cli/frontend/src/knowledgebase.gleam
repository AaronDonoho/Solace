//// The Knowledgebase page (D-140): the shell's own page, holding the guide.

import gleam/list
import gleam/string
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import solace_task.{type Column}

/// A section of the guide: its anchor id, its heading, and its HTML after the heading.
pub type Section {
  Section(id: String, title: String, body: String)
}

/// The Knowledgebase page (D-140): the guide, in the shell's light DOM so its table of contents' anchors
/// work and the shell's theme applies. Hidden while another page shows.
/// `columns` are the project's board columns, as the server's workflow answers
/// them, or the guide's known columns when it answers none (D-140): the
/// guide's column table follows them.
pub fn view(shown: Bool, columns: List(Column)) -> Element(msg) {
  let attributes = case shown {
    True -> [attribute.class("knowledgebase")]
    False -> [
      attribute.class("knowledgebase"),
      attribute.attribute("hidden", ""),
    ]
  }
  html.article(attributes, [
    html.h1([], [html.text("Using Solace")]),
    element.unsafe_raw_html("", "div", [], intro),
    html.nav(
      [attribute.class("toc"), attribute.attribute("aria-label", "Contents")],
      [
        html.ul(
          [],
          list.map(sections(), fn(s) {
            html.li([], [
              html.a([attribute.href("#" <> s.id)], [html.text(s.title)]),
            ])
          }),
        ),
      ],
    ),
    ..list.map(sections(), fn(s) {
      html.section([attribute.id(s.id)], [
        html.h2([], [html.text(s.title)]),
        element.unsafe_raw_html("", "div", [], body_html(s.body, columns)),
      ])
    })
  ])
}

const intro =
  "<p>Solace lets AI coding agents build and change your project while you direct the work. You describe tasks, choose which model works on each one, answer the agents' questions, and approve or reject what they did. The agents do all their work through Solace, which checks and records every change they make.</p>"

/// The guide's sections, in order; their titles are the table of contents.
pub fn sections() -> List(Section) {
  [
    Section(
      "menu",
      "The menu bar",
      "<p>A menu bar at the top of every page has nine pages: <strong>Workspace</strong> (<code>/workspace</code>), <strong>Strategy</strong> (<code>/strategy</code>), <strong>Design</strong> (<code>/design</code>), <strong>Board</strong> (<code>/</code>), <strong>Contracts</strong> (<code>/contracts</code>, or <code>/p/&lt;folder&gt;/contracts</code> for one project in a workspace), <strong>System Review</strong> (<code>/system-review</code>), <strong>Delivery</strong> (<code>/delivery</code>), <strong>Knowledgebase</strong> (<code>/knowledgebase</code>, this guide) and <strong>Settings</strong> (<code>/settings</code>).</p>
<p>If a scheduled review was missed, for example because the app was closed, a yellow banner at the top of <strong>System Review</strong> says which review didn't run and when it was due. <strong>Run now</strong> starts it; <strong>Skip</strong> leaves it for the schedule's next time. Until you open System Review or answer it, the same banner shows on <strong>Delivery</strong>, and the System Review tab flashes.</p>
<p>The right end of the menu bar shows how much of your plan each signed-in agent program has used: its name and a bar for its 5-hour limit. The bar is green below 50%, yellow from 50% and red from 80%. While its 7-day limit is at 80% or more, a second bar for that limit shows below the first. Point at a program to see each of its limits, the percentage used and the time left until it resets, such as <code>2h15m</code>. <strong>not reported</strong> means the program hasn't given a percentage for its 5-hour limit. A program that isn't signed in isn't shown.</p>
<p>On the <strong>Run review</strong> tab of <strong>System Review</strong>, tick the kinds of review you want (Security, Code quality, User experience, Error Logs) and choose <strong>Run review</strong>. An agent reviews the whole workspace without changing it, and each finding becomes a task in Planning. The tab also shows the latest results: the details of the review that ended last. If a review ends while another page is shown, the System Review tab in the menu bar flashes until you open it.</p>
<p>The <strong>Schedules</strong> tab lists the reviews set to run by themselves, with how often each repeats and when it runs next: choose <strong>Add schedule</strong>, tick its kinds and choose Daily, Weekly, Monthly or Once on a date, and a time; click a schedule to change or delete it. Schedules belong to this computer and run while Solace is open, at its local time.</p>
<p>The <strong>Reviews</strong> tab lists every review on this computer, newest first, with when it started and ended, its state (Running, Finished, Failed or Stopped), its kinds, the version reviewed and how many findings it made. Click one to see its details beside the list, with links to its finding tasks and, if it ended unfinished, the reason when there is one.</p>
<p>The <strong>Log</strong> tab shows <code>SYSTEMREVIEWS.md</code>, the record Solace keeps of every completed review, with a link to each finding task; only Solace writes it.</p>",
    ),
    Section(
      "how-it-works",
      "How it works",
      "<p>Your project's code is kept in a store inside the project, in the <code>.solace/</code> folder, where each function, type and constant is a separate entry. The source files on disk are written from that store. Agents never edit files directly. They read and change code one entry at a time through Solace, and every change is type-checked before it is kept.</p>
<p>Agents have no shell and no general file access. They get one tool, Solace, plus web access for looking things up. That means:</p>
<ul>
<li>every change an agent makes goes through Solace's checks, and can be undone;</li>
<li>an agent can't delete files, run arbitrary programs or change Solace's own settings;</li>
<li>anything an agent needs that Solace doesn't offer, it has to ask you for.</li>
</ul>
<p>The drawbacks: an agent is limited to what Solace provides, so some tasks that are easy with a shell (a quick throwaway script, for example) need a command you declare for it. And you shouldn't edit the source files by hand either, because Solace rewrites them from its store.</p>",
    ),
    Section(
      "migrating",
      "Migrating an existing project",
      "<p>To start using Solace on a Gleam project you already have, run <code>solace serve</code> in its folder, open <strong>Workspace</strong> in the menu bar (<code>/workspace</code>) and choose <strong>Migrate this project</strong>. The page stops polling for status when you leave it. Solace makes a copy of the whole folder next to it, called <code>solace-migration</code>, and sets up the copy to use Solace. Your folder isn't changed. You can try Solace in the copy for as long as you like, then switch to it or delete it.</p>
<p>When you start, choose which Gleam projects to set up. You can also give commands that check your app works, one per line, such as a script that starts the app and requests a page. Solace runs each one in your folder before migrating and in the copy afterwards, and compares the results. Without any, only builds and tests are compared.</p>
<p>The copy has exactly the same code as your original, errors included. If a build or a test fails before migrating, it fails in the copy too. That doesn't stop you from switching: fixing it is ordinary work afterwards.</p>
<h3>Keeping your original folder safe</h3>
<ul>
<li>Before running anything, Solace looks in the copy for anything that could change your original folder from there, such as a script that uses the folder's full path. If it finds something, it stops and lists it. Look at each one, then choose <strong>Continue</strong>.</li>
<li>A link that points into your original folder is changed to point at the same place in the copy.</li>
<li>If bubblewrap (<code>bwrap</code>) is installed, your original folder is read-only to every command Solace runs, including agents' commands while you work in the copy. Without it, the report says so.</li>
<li>If the migration stops partway, the copy is kept so you can see what happened. <strong>Delete the copy</strong> removes it.</li>
</ul>
<h3>What Solace checked</h3>
<p>Once the copy is ready, the board shows it, with both folders' paths, and lists what Solace checked. ✓ means fine, ✗ a problem to fix before switching, and ! something worth a look. Choose <strong>Show details</strong> on a line to see the differences or a command's output.</p>
<ul>
<li><strong>Copying your folder:</strong> everything was copied, and which projects were set up.</li>
<li><strong>Your code, written back by Solace:</strong> Solace keeps your code in its own store and writes the files from it. Each file should come out exactly the same, or differ only in blank lines and spacing between definitions. This is compared once, when the copy is made, so changes you make in the copy later don't count against it.</li>
<li><strong>Builds and tests:</strong> each project builds and passes the same tests as before, and your check commands give the same results.</li>
<li><strong>Anything that could reach your original folder:</strong> files, links and settings in the copy that point outside it.</li>
<li><strong>Your original folder:</strong> nothing in it has changed since the copy was made.</li>
<li><strong>Your code without Solace:</strong> with Solace's files removed, your code still builds and passes its tests, so you can stop using Solace at any time.</li>
</ul>
<h3>The buttons</h3>
<ul>
<li><strong>Run the checks again</strong> builds and tests the copy again and compares it with your original folder. Do this after changing the copy.</li>
<li><strong>Switch to the copy</strong> moves your original folder to <code>&lt;name&gt;.pre-solace</code> and puts the copy in its place, then builds and tests it there. If that fails, both folders go back. It's available once nothing is marked ✗. If you changed your original folder after the copy was made, Solace won't switch, since you'd lose those changes, and lists what changed.</li>
<li><strong>Delete the copy</strong> deletes the copy and anything done in it. Your original folder stays as it is.</li>
<li><strong>Switch back</strong>, after switching, puts your old folder back and moves the Solace version to <code>solace-migration</code>, with any work done in it since.</li>
</ul>
<p>The board reconnects by itself while Solace restarts in the new place.</p>",
    ),
    Section(
      "projects",
      "Several projects on one board",
      "<p>One board can show several projects: those in one folder, the <em>root</em>. The root's own project, if it has one, comes first, then any project in a folder below it. The <strong>Projects</strong> section of the <strong>Workspace</strong> page (<code>/workspace</code>) adds an already set up project back to the board, removes one, or creates a new one: choose <strong>Language</strong> (<strong>Gleam</strong> or <strong>Rust</strong>), give a package name, and optionally a folder; for a Gleam project, also choose whether it runs on Erlang or JavaScript (<strong>Runs on</strong> applies only to Gleam). Solace runs <code>gleam new</code> or <code>cargo new</code> and sets the project up. Every project stays inside the root; a folder outside it, or reached through a link, is refused. The list is kept in the root's <code>solace.toml</code>.</p>
<p>Each project keeps its own tasks, settings, <code>AGENTS.md</code> and agents, and agents in different projects can work at the same time. An agent changes only its own project, but can read the others, for example to see how a project it depends on works. Reading never waits for another project's agent. A lane names its project's folder, counts its tasks, and has its own <em>Contract view</em>; select the folder name to fold the lane away. When every project uses the same columns they share one header row; otherwise each lane names its own. Notices start with the project's folder. A notice's Show task button opens its task on the tab that has the news (Questions for a question, Notes when the run left a note, else Runs) and scrolls it into view.</p>",
    ),
    Section(
      "tasks",
      "Tasks",
      "<p>A task is a piece of work you write for an agent: a title and a description. The description can refer to existing behavior, ask for changes, suggest something new, or just ask a question.</p>
<p>Tasks are created on the <strong>Strategy</strong> page with <strong>New task</strong>, and show on the board from then on. Select a task to see it: under its title are the model and effort to use, an editor, the actions you can take (with <em>Add note</em>), and tabs for its details, notes, questions, runs and changes, newest first. To change a task's title, description or order, use <em>Edit</em> on its Details tab. Descriptions, notes and instructions are markdown, styled as you write; images can be added once the task exists. A card shows ✓ once the task is approved. When an agent asks a question or a run ends, a notice appears in the corner of the board.</p>
<p>The editor takes markdown for notes, answers and instructions. Its buttons add headings, bold, code and code blocks, bulleted and numbered lists, quotes and links. The editor shows the markdown styled as you write: headings, bold, code, quotes and links look as they will, and images show in place. The marks that make them (<code>#</code>, <code>**</code>, backticks, <code>&gt;</code>, a link's address) show only on the line you are editing. To add an image (PNG, JPEG, GIF or WebP, up to 5 MB), paste it, drop it on the editor or choose <em>Image</em>. Agents see the images in the notes they are given. Each note can be collapsed, and an agent's note names the run that wrote it.</p>
<p>Each column says what an agent may do there. In <strong>Planning</strong>, <em>investigate</em> starts an agent that looks into the task and reports back: an answer to a question, or a plan for the change. It changes nothing. If the task was only a question, complete it once you have the answer. Otherwise assign it, and the agent that does the work gets the report with the task's other notes. An agent changes the project only once the task is <strong>Assigned</strong>. A review agent, in Review or Assigned, looks at what the task changed and gives feedback.</p>
<h3>The columns</h3>
<!--columns-->
<p>A task can also be in the <strong>Backlog</strong>: written, but not active yet. The board doesn't show Backlog tasks; they are on the <strong>Strategy</strong> page, where <em>Plan</em> brings one to Planning and <em>Back to backlog</em> puts a planned one on hold. When a feature becomes active, its Backlog tasks move to Planning by themselves.</p>
<p><em>Back to planning</em> keeps the task's changes and clears any approval, as reassign does. Stop the task's agent first: it is refused while one is working.</p>
<p>A task with an agent on it says so on its card: <em>Agent investigating</em>, <em>Agent working</em>, <em>Agent reviewing</em>, <em>Waiting for your answer</em> or <em>Agent paused</em>.</p>
<p>If a review finds problems, enter any additional instructions in the editor and choose <em>reassign</em>. The task returns to Assigned and a work agent gets the review feedback and notes. Existing changes are kept, and any approval is cleared. You can select another model first. Wait for an active review to finish before reassigning. <em>Start over</em> instead undoes the task's changes before starting another agent.</p>
<p>You can pause any task that isn't finished, and resume it later. A paused agent stops at its next step and keeps what it knows.</p>
<p>A task can't be completed until you approve it. If you move an approved task anywhere else, for example by starting over, it loses the approval.</p>
<p><strong>Cancel</strong> and <strong>Complete</strong> ask for confirmation. Cancel stops the task's agents and reverts its changes. Complete keeps the changes and closes the task, removing its undo records; the board cannot reopen or revert it afterwards. Dismissing either dialog leaves the task and your entered instructions unchanged.</p>
<p>You can change the columns and what's allowed in each in the project's <code>solace.toml</code> (see Settings below).</p>
<h3>Questions and attention</h3>
<p>Solace keeps the author's conversation through investigation, implementation and review fixes when compatible. Each review starts fresh. Changing models or losing a conversation automatically gives the next agent a handoff with feedback, changes and verification results. You do not need to manage sessions. Finishing agents get time to exit normally; author conversations are cleaned up when the task is completed or canceled, and reviewer conversations after their review.</p>
<p>When an agent needs a decision, it asks a question with a few options, and the task stays in Assigned, marked <strong>Needs attention</strong>. The agent waits, keeping everything it has learned so far. Pick an option or submit a written answer. Once every pending question is answered, the same agent automatically carries on. An investigating agent stays in Planning and continues the same way. If you paused the task, answers are saved and it stays paused until you choose <em>resume</em>. If you'd rather start fresh, <em>new agent</em> starts another one, which gets the task's notes and your answers.</p>
<p>An agent can't change the project's settings (<code>solace.toml</code>) itself. When a task needs one, for example a new command to build the app, the agent proposes the change as a question titled <em>Change solace.toml</em>, showing the lines it would remove (<code>-</code>) and add (<code>+</code>). <em>Approve</em> writes it; <em>Reject</em>, or a written answer, leaves the file alone and tells the agent why. If the file was changed after the agent proposed it, approving does nothing and the agent is told to propose again.</p>
<p>A task marked <strong>Needs attention</strong> is waiting on you. That happens when an agent asks a question, when a discussion is waiting for your reply, when an agent stops unexpectedly (it crashed, ran out of time, lost its connection, or its model became unavailable), or when Solace was restarted while an agent was working. The reason is shown on the task, together with the agent's last message when there is one. The run's activity shows everything that led up to it. The mark goes away when you next act on the task, except when an agent is waiting on your question, a discussion is waiting for your reply, or a working agent stopped. A waiting question or stopped agent keeps its mark until that agent carries on, a new agent starts, or the task is stopped, canceled or completed; a waiting discussion keeps it until you reply or end the discussion. (<em>Blocked</em> is kept for tasks that will depend on other tasks.) Likewise, <strong>Agent finished</strong>, <strong>Report ready</strong> or <strong>Review ready</strong> marks a task whose agent has finished its work, investigation or review, until you next act on it. To continue, reassign it or start a new agent, and choose a different model if the first one isn't working.</p>
<p>When an agent finishes a work run, an investigation or a review, Solace plays a sound. A question, a failed run or a discussion waiting on you plays a different sound instead. Both are on by default; turn either off in <strong>Settings</strong> → <strong>Notifications</strong>.</p>
<h3>Following an agent</h3>
<p>Every run of an agent is listed under <em>Runs</em> on the task, newest first. <em>Follow live</em> shows what the agent is doing as it happens: its messages, its thinking, and each Solace command it runs. Open a command to see what it sent and what came back; a ✗ marks a command that failed. <em>Show activity</em> does the same for a run that has ended. It's a view only, so you can't interrupt or talk to the agent from it. Use a note, an answer or pause for that.</p>
<h3>Undoing a task</h3>
<p><em>Cancel</em> and <em>start over</em> undo everything the task changed, bringing the code and files back to how they were before it started. Solace refuses to undo a task when that would affect another open task: if a later task changed the same code, or depends on something this task added. The refusal names the other task, so you can undo that one first or leave things as they are.</p>
<p>Solace doesn't keep a history beyond that. Use your own version control (such as git) for history.</p>
<h3>Changes made outside Solace</h3>
<p>Code is meant to change through tasks, but you can still edit files yourself, pull from git or switch branches. Solace never writes over a source file it didn't write last. It reads your edit in instead.</p>
<p>If an agent is working, the edit becomes part of that agent's task and shows in its review. If no agent is working, the edit goes to a task called <em>Unexpected Changes</em>, marked with a yellow hazard sign, in <em>needs_review</em>. Its note lists what changed and whether the code still compiles. <em>Approve</em> and <em>complete</em> it to keep the changes, or <em>cancel</em> it to put back the code Solace had. No agent starts work until it is completed or canceled, so agents never build on code nobody has looked at. You can also <em>reassign</em> it to have an agent fix it.</p>
<p>Code that came from Solace stays quiet: when you pull or switch to a branch whose code was approved in Solace, it is read in without a task. That works through <code>.solace/approved</code>, a list Solace keeps current; commit it with your code. Only Gleam files under <code>src/</code> and <code>test/</code> count. Other files you add, such as data or documents, never raise <em>Unexpected Changes</em>.</p>",
    ),
    Section(
      "models",
      "Models",
      "<p>You choose a model each time you assign a task or start a new agent. Solace runs the model through an agent program you already have installed and signed in to: the <strong>Codex CLI</strong> for OpenAI models, or <strong>Claude Code</strong> for Claude models. Solace doesn't store any credentials itself.</p>
<p>A list of current major models is built in. A model that can't be started right now is greyed out in the list, with the reason: the agent program isn't installed, it isn't signed in, or a key it needs isn't set.</p>
<p>Add your own models, or change the built-in ones, in <code>~/.config/solace/config.toml</code>:</p>
<pre>task_timeout = 3600            # seconds an agent may work; time spent waiting for you doesn't count

[[models]]                     # a model through the normal Codex sign-in
id = \"codex-terra-high\"
label = \"Codex · Terra (high effort)\"
agent = \"codex\"
model = \"gpt-5.6-terra\"
effort = \"high\"

[[models]]                     # any OpenAI-compatible endpoint, through Codex
id = \"local-qwen\"
label = \"Qwen3 Coder (local)\"
agent = \"codex\"
model = \"qwen3-coder\"
endpoint = { kind = \"openai\", base_url = \"http://localhost:11434/v1\", key_env = \"LOCAL_LLM_KEY\" }

[[models]]                     # any Claude-compatible endpoint, through Claude Code
id = \"proxy-sonnet\"
label = \"Sonnet via our proxy\"
agent = \"claude\"
model = \"claude-sonnet-5-5\"
endpoint = { kind = \"anthropic\", base_url = \"https://llm-proxy.example.com\", key_env = \"PROXY_KEY\" }</pre>
<ul>
<li><code>effort</code> is the model's default. The board lets you pick another effort for each action: low, medium, high or xhigh for Codex, and also max for Claude Code. Changing it starts the agent's conversation afresh, with a handoff.</li>
<li>An entry with the same <code>id</code> as a built-in model replaces it. Add <code>presets = false</code> at the top to hide the built-in list.</li>
<li>An endpoint's key is never written in the file. <code>key_env</code> names an environment variable that holds it, and Solace reads that variable when it starts the agent. Leave <code>key_env</code> out for an endpoint that needs no key.</li>
<li>Codex talks to OpenAI-compatible endpoints through the Responses API, so the endpoint has to support it.</li>
</ul>",
    ),
    Section(
      "contract-view",
      "Contract view",
      "<p>When a task changes the project, its Changes tab shows a review summary and a link to the contract view. The graph reports entry points, logic, derived effects, tests and project files. Effects are inferred from known calls and external declarations; they are not guarantees. Review compares the current project with its state before the task, and you can run the task's tests from the view API. Open <a href=\"/contracts\">Contracts</a> to explore the drawing sheet. Search by name or summary, select a box to expand its connections and read its detail. The panel on the right has tabs: Review (for a task), Details (the box you opened) and Files, which lists the project’s files grouped as watched, protected and unwatched; click one to read it in place of the drawing. Close folds the panel to its tabs. The house button returns to the default view; disconnected entries fill rows. The header names the project and the task under review. A note says when no effects were found. On a phone, open Legend for kind colors and connector meanings. Drag the sheet to pan (dragging never selects), or use the zoom buttons. The selected box has a thick border. A box shows +N for connections not yet drawn, or − when expanded; arrows point from a function to what it calls, uses or tests (hover a connector to read it). Drag the panel’s left edge to resize it. Keys: arrows or WASD move between boxes, Shift with them pans, Ctrl+Up and Ctrl+Down zoom, Space expands a box, C collapses it, Shift+Space expands everything, Shift+C collapses everything (the two arrow buttons by the zoom buttons do the same) and Enter opens a box. A box with no connections has nothing to expand. A task’s review link marks additions, changes and removals and runs its tests when needed. Show source gives the source text; for a function the task changed, it shows what changed. Run forms and replay come later.</p>
<p>Each file in the graph is labeled with how Solace treats it: watched, protected or unwatched, as described below.</p>",
    ),
    Section(
      "files",
      "What agents can touch",
      "<p>Solace puts every file in the project into one category, named for what Solace does with it:</p>
<table>
<tr><th>Category</th><th>Files</th><th>What agents can do</th></tr>
<tr><td>Graph</td><td>Gleam files in <code>src/</code> and <code>test/</code>, held as symbols</td><td>Read and change code through Solace, one entry at a time</td></tr>
<tr><td>Watched</td><td>Every other text file up to the size limit, including <code>gleam.toml</code></td><td>Read and write, checked by any validator you declare; undoing a task restores them</td></tr>
<tr><td>Protected</td><td><code>solace.toml</code>, <code>AGENTS.md</code> and the skills folder (<code>skills/</code> by default)</td><td>Read; a change to <code>solace.toml</code> or <code>AGENTS.md</code> waits for your approval; skills they only read</td></tr>
<tr><td>Unwatched</td><td><code>.git/</code>, build output, anything <code>.gitignore</code> ignores, paths you list under <code>unwatched</code>, binary or oversized files</td><td>Read and write</td></tr>
<tr><td>Internal</td><td><code>.solace/</code>, Solace's own files, and any other Solace project inside this one</td><td>Nothing</td></tr>
</table>
<p>File writes are limited to 256 KiB unless you change <code>watch_limit</code>, and require a current read or an exact replacement. Watched and unwatched file contents never appear in symbol searches.</p>",
    ),
    Section(
      "settings",
      "Settings",
      "<p><code>solace.toml</code> in the project's root holds the project's settings. <code>solace create</code> creates a starter file if it is missing and preserves an existing one. Only you edit it; agents can read it, and an agent that needs a change has to ask you. Every part is optional.</p>
<p><strong>Settings</strong> in the menu bar also has a <strong>Notifications</strong> tab. It has a sound for when an agent finishes and another for when a task needs your attention. Both are on by default, and each has its own switch.</p>
<p>Its <strong>Usage</strong> tab sums up how you have used Solace on this computer: the parts you used and didn't, how runs went, how you talk to agents, where you got stuck, and the tokens (pieces of text a model reads and writes) a typical run and a completed task took. Choose the period and the Solace versions it covers. To share it, choose <strong>Copy summary</strong> and paste it into an email; Solace sends nothing itself. It holds no message text, code or file paths, and no names of projects, tasks or people.</p>
<pre>watch_limit = 262144                       # bytes
unwatched   = [\"priv/generated/\"]
skills      = \"skills\"      # the skills folder, listed in every agent's brief; this is the default

[validators]                               # must pass before a file change is kept
\"priv/**/*.html\" = [\"tidy\", \"-q\", \"-e\", \"{file}\"]

[commands]                                 # extra commands agents may run
smoke = { run = [\"gleam\", \"run\", \"-m\", \"smoke\"], timeout = 60 }</pre>
<p>Agents can always check, test, format and build the project. Under <code>[commands]</code> you add anything else they may run. Commands run without a shell, so agents can't chain or alter them, and they can pass extra arguments only to a command that sets <code>args = true</code>.</p>
<p>Skills are your own instructions for agents, kept in the skills folder: <code>skills/</code>, or the folder named by the <code>skills</code> setting. Each skill is a subfolder with a <code>SKILL.md</code>, or a single <code>&lt;name&gt;.md</code> file in the folder, with its <code>name</code> and <code>description</code> as the first lines, between <code>---</code> markers; a skill with no description is listed by its first line. Every agent's brief lists your skills, one line each, and the agent reads the ones whose description matches its task. Agents can read skills and never change them. Solace never runs a skill's scripts: if a skill needs a tool, add it under <code>[commands]</code> and the skill can name it.</p>
<p>A <code>[board]</code> section replaces the default columns and actions. It's described in the Solace repository's board specification.</p>",
    ),
    Section(
      "limits",
      "Limits for now",
      "<ul>
<li>Projects are written in Gleam or Rust; a Rust project is one crate.</li>
<li>One agent works on a project at a time. While one is working, assigning another task in that project is refused.</li>
<li>A task belongs to one project. Its agent can read the other projects but can't change them, even one its project depends on.</li>
<li>Tasks that are still open aren't kept apart: a later task sees the unapproved changes of earlier ones.</li>
<li>The board runs on your machine only, for one person, with no sign-in.</li>
</ul>",
    ),
  ]
}

/// Where a section's body has the project's column table drawn in.
const columns_marker = "<!--columns-->"

/// What the guide says about a column, by its id: its label, what it means and
/// what you can do there. The guide's own words, so they carry markup.
const column_notes = [
  #(
    "backlog",
    "Backlog",
    #(
      "Written, but not active yet",
      "On the <strong>Strategy</strong> page: <em>Plan</em> brings it to Planning, and <em>Back to backlog</em> puts a planned one on hold",
    ),
  ),
  #(
    "planning",
    "Planning",
    #(
      "You're shaping the task",
      "Ask an agent to investigate it, assign it to a model, complete it (when it only needed an answer), or cancel it",
    ),
  ),
  #(
    "assigned",
    "Assigned",
    #(
      "An agent is working, or needs your answer or stopped (the card is marked <em>Needs attention</em>)",
      "Answer it, reassign it, start a new agent, ask for a review, send it back to planning (once no agent is on it), or cancel it",
    ),
  ),
  #(
    "needs_review",
    "Review",
    #(
      "The agent says it's finished",
      "Approve it, then complete it; ask for an agent review; reassign it for fixes; start over; send it back to planning; or cancel it",
    ),
  ),
  #("complete", "Complete", #("Finished", "Nothing")),
  #("cancelled", "Canceled", #("Dropped", "Send it back to planning")),
]

/// A column the guide has no words for: the project's own settings decide.
const column_generic = #(
  "Set by the project's own workflow",
  "What the project's settings allow there",
)

/// The column table, drawn from the columns the shell passes (D-140): one row
/// per column, in their order, with the guide's words for the columns it
/// knows. A label may come from the project's settings, so it is escaped; the
/// guide's words are markup already.
fn column_table(columns: List(Column)) -> String {
  let row = fn(column: Column) -> String {
    let #(meaning, actions) = case
      list.find(column_notes, fn(note) { note.0 == column.id })
    {
      Ok(#(_, _, notes)) -> notes
      Error(_) -> column_generic
    }
    "<tr><td>"
    <> escape(column.label)
    <> "</td><td>"
    <> meaning
    <> "</td><td>"
    <> actions
    <> "</td></tr>"
  }
  "<table>\n<tr><th>Column</th><th>What it means</th><th>What you can do</th></tr>\n"
  <> string.join(list.map(columns, row), "\n")
  <> "\n</table>"
}

/// Text that comes from the project's settings, made safe to put in the page.
fn escape(text: String) -> String {
  text
  |> string.replace("&", "&amp;")
  |> string.replace("<", "&lt;")
  |> string.replace(">", "&gt;")
}

/// A section's body, with the column table in its marked place.
fn body_html(body: String, columns: List(Column)) -> String {
  string.replace(body, columns_marker, column_table(columns))
}

/// The columns the guide knows, for when the server answers no workflow: the
/// default board's, in its order.
pub fn known_columns() -> List(Column) {
  list.map(column_notes, fn(note) {
    let #(id, label, _) = note
    solace_task.Column(id, label, [], False, "")
  })
}
