//! Strategy runs (D-93): an agent plans with the human on the Strategy page.
//! The run is a root record, not a task's; its agent reads and replies, and
//! changes no code. A module of `board`, whose helpers it uses.

use super::*;

use serde_json::Value;
use serde_json::json;
use crate::board::task_model::all_tasks;
#[cfg(test)] use crate::board::task_model::adopt_tasks;
use crate::board::runs::REPLIED;
use crate::board::runs::persists;
use crate::board::runs::spawn_agent;
use crate::board::runs::GRACEFUL_EXIT;
use crate::board::runs::supervise;
use crate::board::runs::Watch;
use crate::board::runs::cut_line;
use crate::board::runs::step_line;
use crate::board::runs::transcript;
use crate::board::setup::system;
use crate::board::setup::chosen_model;
use crate::board::runs::REJECTED;
use crate::board::runs::failed_step_line;
/// Runs strategy run `rid`'s agent until it exits.
pub(crate) fn strategy_process(top: &Path, rid: &str) -> Result<(), Failure> {
    workspace_process(top, rid, strategy_brief, false)
}
/// A strategy run's role (Spec 15 §6).
pub(super) const STRATEGY_ROLE: &str = concat!(
    "Plan with the human: the tasks, features, milestones and vision on the Strategy page. ",
    "Propose the smallest version that meets the need, and name in your note what you left out. ",
    "Say once if the need or vision doesn't justify part of a request. ",
    "Before planning, check the request against the decisions, the vision, its feature and the plan. ",
    "If doing it would undo or break what one of them states, not merely differ in detail, ",
    "ask in a `strategy note` first: name both sides in the human's terms, ",
    "with options to go ahead (then propose the changed decision), change the request, or drop it. ",
    "Read the human's message literally: the problem or need is the request, so don't invent a process around it; ",
    "ground the plan in the records and code you read, and say what is uncertain rather than filling it in. ",
    "When something is missing, make the smallest grounded assumption, name it in one line, and ask only when ",
    "the choice changes what will be built or risks real loss. ",
    "Keep what the human asked for separate from what you recommend; if you propose a specific solution, ",
    "say plainly that it is merely a cursory suggestion, not a prescription, and the human decides. ",
    "Write a task, feature or milestone body so it names only the user-interface behavior the human asked for, ",
    "and ask the human for any other user-interface detail instead. ",
    "Don't make measurement, investigation, benchmarking or another step a precondition unless the human asked ",
    "for it, or a decision or spec requires it; if one isn't feasible here, say so briefly and still propose the next useful action. ",
    "Keep notes conversational: use plain language, and explain any term a non-specialist may not know. ",
    "This run is read-only: it changes no code, and every plan change is the human's. ",
    "To propose one, send `strategy task|feature|milestone` (the id to edit, none to create) ",
    "and the request's fields as a JSON object in `text`, ",
    "or `strategy vision` with the new vision in `text`, alone in its call; ",
    "or `strategy decision` with one entry in `text`: a `## <title>` line, what was decided, and a `Why:` line, ",
    "or `## D-<n> <title>` to change that record; ",
    "the call returns on the human's answer or next message, and says which; a proposal stays open until answered, and an approval's reply gives the new record's id. ",
    "The fields: a task `title`, `body`, `feature`, `milestone`, `dependsOn` (task ids), ",
    "with `scope` (the workspace's project folders, listed in the brief) only when creating; ",
    "a feature `title`, `body`, `milestone`, `state` (proposed: suggested, not agreed; upcoming: agreed and queued; ",
    "active: work started, and only then do its tasks show on the board; ",
    "complete, which an active feature becomes by itself once all its tasks are final; or canceled); ",
    "a milestone `title`, `body`, `targetDate`, `state`; and `rank` for any of them only when editing. ",
    "Any other field is refused. ",
    "A `title` names the work in a few words (about 3–7), ",
    "prefixed with the feature's short name when that helps (`extract: JS FFI files`); ",
    "mechanism, conditions, error codes and lists go in `body`. ",
    "The human sees a proposal as its fields: `body` rendered as Markdown, the others as plain text. ",
    "An edit shows only the fields that change, as `old → new`, with the body as a diff; a create shows all of them. ",
    "Read the plan with `strategy list` (a line per record, then the vision; `--archived` adds archived tasks) ",
    "and `strategy show <task|feature|milestone> <id>...` (several ids at once), ",
    "which gives the ids the record links to, then the record in brief: ",
    "a task's notes, questions and runs one line each. ",
    "`strategy show note <task> <notes>` gives those notes in full (`3,7,10..12`, or `all`); ",
    "a reply stops at the end of a note and names the rest in a `Next:` line, ",
    "and a note too long for one reply comes in parts, its `Next:` line ending in `--from <n>` to read on. ",
    "A task's run log is `strategy show run <task> <run>` (one line per step; `--failed` lists just the failed steps), ",
    "then `strategy show run <task> <run> 3,7,10..12` for those in full, or `all`, stopping the same way. ",
    "Read code and designs with `view`, `inspect`, `refs`, `find`, `grep`, `files`, `read`, ",
    "`design list` and `design show <id>` ",
    "(`help <command>` gives its options), adding `--project <folder>` for a project below the root; ",
    "`grep` searches its text as written, case-insensitive ",
    "(quotes around the whole text are dropped), with `--in <path>` to choose a file or folder, ",
    "`--context n` for lines around a match, and no regex; ",
    "`read <path> --lines 5..9` reads lines of a file. ",
    "Cite code by name (`lockdown.dispatch`, `checkout.pay`), not `file:line`: line numbers move. ",
    "In notes and proposals, name tasks, features and milestones as `task:<id>`, `feature:<id>` or `milestone:<id>`, ",
    "written bare and never inside backticks: ",
    "a bare reference renders as a link with the record's title, and a code span stays literal. ",
    "The human's message is the last note. ",
    "Reply only with `strategy note`: `command` is just `strategy note`, and the whole reply goes in `text`, in short Markdown: ",
    "lead with the answer, then only what the human needs to act on. ",
    "The call waits and returns the human's next message or answer, which may already be waiting. ",
    "Text outside `strategy note` shows only in this run's live transcript on the page, ",
    "so anything the human should keep goes in a `strategy note`. ",
    "Keep replying until a call says the run has ended, then stop.",
);
/// A strategy run's prompt: its role, the record it started on, the vision, decision titles and notes.
pub(super) fn strategy_brief(top: &Path, run: &Value, involvement: &str, detail: &str, asking: &str) -> String {
    let mut out = format!(
        concat!(
            "You are planning with the human on this project's Strategy page. ",
            "You work only through the Solace tool: there is no shell and no file access.\n{}\n",
        ),
        STRATEGY_ROLE
    );
    out += &super::briefs::behavior_sections(involvement, detail, asking, "strategy note", "strategy");
    let c = &run["context"];
    match (c["kind"].as_str(), c["id"].as_str()) {
        (Some(kind @ ("task" | "feature" | "milestone")), Some(id)) => match strategy_show(top, kind, id) {
            Ok(record) => out += &format!("\nThis run is about the {kind} {id}:\n{}\n", serde_json::to_string_pretty(&record).unwrap()),
            Err(_) => out += &format!("\nThis run is about the {kind} {id}, which no longer exists.\n"),
        },
        _ => out += "\nThis run is about the whole Strategy page.\n",
    }
    let vision = tasks::vision(top)["text"].as_str().unwrap_or("").trim().to_string();
    if !vision.is_empty() {
        out += &format!("\nVision:\n{vision}\n");
    }
    out += &super::briefs::personas_section(top);
    // Reads without `--project` go to the root's own project; a folder of projects has none.
    let projects = workspace::members(top).unwrap_or_default();
    let own = projects.iter().any(|p| p == ".");
    if !own {
        out += &format!(
            "\nThe root is a folder of projects, not a project: add `--project <folder>` to every read. Its projects: {}.\n",
            projects.join(", ")
        );
    }
    // The workspace's skills (D-27): role skills in full, the rest listed.
    out += &skills::section_for(&[top], own.then_some(top), "strategy");
    out += &format!("A proposed task's `scope` takes only these project folders: {}.\n", projects.join(", "));
    out += &crate::decisions::section(top, "strategy");
    let notes: Vec<String> = run["notes"]
        .as_array()
        .map(|ns| {
            ns.iter().map(|n| format!("- {}: {}", n["author"].as_str().unwrap_or(""), n["text"].as_str().unwrap_or("").trim())).collect()
        })
        .unwrap_or_default();
    if !notes.is_empty() {
        out += &format!("\nNotes so far:\n{}\n", notes.join("\n"));
    }
    let questions: Vec<String> = run["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| {
            format!(
                "- {}\n  Answer: {}",
                q["text"].as_str().unwrap_or("").trim().replace('\n', "\n  "),
                q["answer"].as_str().unwrap_or("unanswered")
            )
        })
        .collect();
    if !questions.is_empty() {
        out += &format!("\nProposals so far (an unanswered one is still open):\n{}\n", questions.join("\n"));
    }
    out
}
/// `strategy list` (D-101): a line per record, then the vision; archived tasks only with `archived`.
pub(super) fn strategy_list(top: &Path, archived: bool) -> Out {
    let q = |v: &Value| v.as_str().unwrap_or("-").to_string();
    let tasks = all_tasks(top)?;
    let mut out = String::from("Tasks:\n");
    for t in tasks.iter().filter(|t| archived || t["archivedTime"].is_null()) {
        out += &format!("{} {} f:{} m:{} {}\n", q(&t["id"]), q(&t["column"]), q(&t["feature"]), q(&t["milestone"]), q(&t["title"]));
    }
    out += "\nFeatures:\n";
    for f in tasks::records(top, "features") {
        out += &format!("{} {} m:{} {}\n", q(&f["id"]), q(&f["state"]), q(&f["milestone"]), q(&f["title"]));
    }
    out += "\nMilestones:\n";
    for m in tasks::records(top, "milestones") {
        out += &format!("{} {} #{} {}\n", q(&m["id"]), q(&m["state"]), m["rank"].as_f64().unwrap_or(0.), q(&m["title"]));
    }
    out += &format!("\nVision:\n{}\n", tasks::vision(top)["text"].as_str().unwrap_or(""));
    Ok(out)
}
/// `strategy show`: one task, feature or milestone as `record`, with `links`, the
/// ids of the records it links to.
pub(super) fn strategy_show(top: &Path, kind: &str, id: &str) -> Result<Value, Failure> {
    let all = all_tasks(top)?;
    let ids = |of: &[&Value]| -> Vec<Value> { of.iter().map(|v| v["id"].clone()).collect() };
    let (record, links) = match kind {
        "task" => {
            let Some(t) = all.iter().find(|t| t["id"] == id) else { return err("E7023", format!("unknown task {id}")) };
            crate::board::task_model::refuse_damaged(t)?;
            let runs: Vec<&Value> = t["runs"].as_array().map(|rs| rs.iter().map(|r| &r["id"]).collect()).unwrap_or_default();
            (compact_task(t), json!({"feature": t["feature"], "milestone": t["milestone"], "dependsOn": t["dependsOn"], "runs": runs}))
        }
        "feature" => {
            let Some(f) = tasks::record(top, "features", id) else { return err("E7023", format!("unknown feature {id}")) };
            let held: Vec<&Value> = all.iter().filter(|t| t["feature"] == id).collect();
            let links = json!({"milestone": f["milestone"], "tasks": ids(&held)});
            (f, links)
        }
        "milestone" => {
            let Some(m) = tasks::record(top, "milestones", id) else { return err("E7023", format!("unknown milestone {id}")) };
            let held: Vec<&Value> = all.iter().filter(|t| t["milestone"] == id).collect();
            let features = tasks::records(top, "features");
            let features: Vec<&Value> =
                features.iter().filter(|f| f["milestone"] == id || held.iter().any(|t| t["feature"] == f["id"])).collect();
            (m, json!({"features": ids(&features), "tasks": ids(&held)}))
        }
        _ => return err("E7001", "strategy show takes task, feature or milestone, and an id; or run, a task id and a run id"),
    };
    // `links` sorts first, so a cut reply loses the record's end, never the links.
    Ok(json!({"links": links, "record": record}))
}
/// `strategy show note` (D-101): a task's notes in full, named by number (`3,7..9`) or `all`.
pub(super) fn strategy_note_show(top: &Path, tid: &str, notes: &str) -> Result<Value, Failure> {
    let Some(t) = all_tasks(top)?.into_iter().find(|t| t["id"] == tid) else { return err("E7023", format!("unknown task {tid}")) };
    crate::board::task_model::refuse_damaged(&t)?;
    let all = t["notes"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        return err("E7001", format!("task {tid} has no notes"));
    }
    let numbered = |i: usize| {
        let mut n = all[i].clone();
        n["note"] = json!(i + 1);
        n
    };
    let picked = match notes {
        "all" => json!((0..all.len()).map(numbered).collect::<Vec<_>>()),
        spec => json!(parse_number_list(spec, all.len(), "notes")?.into_iter().map(|n| numbered(n - 1)).collect::<Vec<_>>()),
    };
    Ok(json!({"task": tid, "notes": picked}))
}
/// A list like `3,7,10..12`: numbers and ranges within `1..=n`; `noun` names the items in an error.
pub(crate) fn parse_number_list(spec: &str, n: usize, noun: &str) -> Result<Vec<usize>, Failure> {
    let bad = || Failure(format!("E7001 {noun} are numbers and ranges such as 3,7,10..12, within 1..{n}; or `all`"), 1);
    let mut out = vec![];
    for part in spec.split(',') {
        let (a, b) = part.split_once("..").unwrap_or((part, part));
        let (a, b): (usize, usize) = (a.trim().parse().map_err(|_| bad())?, b.trim().parse().map_err(|_| bad())?);
        if a == 0 || a > b || b > n {
            return Err(bad());
        }
        out.extend(a..=b);
    }
    Ok(out)
}
/// One line for a note: its number, author, time, and first line cut to 100.
fn note_line(i: usize, n: &Value) -> String {
    let time = n["time"].as_u64().map(|t| t.to_string()).unwrap_or(String::new());
    format!(
        "{} {} {time}: {}",
        i + 1,
        n["author"].as_str().unwrap_or(""),
        cut_line(n["text"].as_str().unwrap_or("").lines().next().unwrap_or(""))
    )
}
/// One line for a question: its number, text's first line, and answer.
fn question_line(i: usize, q: &Value) -> String {
    format!(
        "{} {}: {}",
        i + 1,
        cut_line(q["text"].as_str().unwrap_or("").lines().next().unwrap_or("")),
        q["answer"].as_str().unwrap_or("unanswered")
    )
}
/// One line for a run: its id, kind, state and model.
fn run_line(r: &Value) -> String {
    let field = |k: &str| r[k].as_str().unwrap_or("");
    format!("{} {} {} {}", field("id"), field("kind"), field("state"), field("model"))
}
/// A task for `strategy show` (D-101): its own fields, notes, questions and runs one line each, no `conversation` and no run `log`s.
fn compact_task(t: &Value) -> Value {
    let lines = |key: &str, make: fn(usize, &Value) -> String| -> Vec<Value> {
        t[key].as_array().map(|a| a.iter().enumerate().map(|(i, v)| json!(make(i, v))).collect()).unwrap_or_default()
    };
    json!({
        "id": t["id"], "title": t["title"], "body": t["body"], "column": t["column"], "scope": t["scope"],
        "feature": t["feature"], "milestone": t["milestone"], "dependsOn": t["dependsOn"],
        "createdTime": t["createdTime"], "closedTime": t["closedTime"], "archivedTime": t["archivedTime"],
        "notes": lines("notes", note_line), "questions": lines("questions", question_line),
        "runs": t["runs"].as_array().map(|rs| rs.iter().map(|r| json!(run_line(r))).collect::<Vec<_>>()).unwrap_or_default(),
    })
}
/// `strategy show run`: a task's run without its `log`, and its transcript's
/// steps: one line each, in full for `steps` (`3,7,10..12`) or `all`.
pub(super) fn strategy_run_show(top: &Path, tid: &str, rid: &str, steps: Option<&str>) -> Result<Value, Failure> {
    let (run, entries) = run_with_steps(top, tid, rid)?;
    let picked = steps.is_some();
    if entries.is_empty() && picked {
        return err("E7001", format!("run {rid} has no steps"));
    }
    let numbered = |i: usize| {
        let mut e = entries[i].clone();
        e["step"] = json!(i + 1);
        e
    };
    let steps = match steps {
        None => json!(entries.iter().enumerate().map(|(i, e)| step_line(i, e)).collect::<Vec<_>>()),
        Some("all") => json!((0..entries.len()).map(numbered).collect::<Vec<_>>()),
        Some(spec) => json!(parse_number_list(spec, entries.len(), "steps")?.into_iter().map(|n| numbered(n - 1)).collect::<Vec<_>>()),
    };
    let run = if picked { json!(run_header(&run)) } else { run };
    Ok(json!({"run": run, "steps": steps}))
}
/// A reply cut to `budget` bytes, saying so.
fn within(text: String, budget: usize) -> String {
    if text.len() <= budget {
        return text;
    }
    let cut = (0..=budget.saturating_sub(160)).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
    let ids = if text.starts_with('[') { "fewer ids, or " } else { "" };
    format!("{}\n… cut at the reply limit; ask for {ids}notes and steps by number (`strategy show note|run`).\n", &text[..cut])
}
/// A reply of notes or steps (under `key`, each numbered by `number`) within
/// `budget` (D-105): it stops at the end of one and names the rest in a
/// `Next: <next> <numbers>` line, so none is cut midway. A first one over the
/// limit by itself comes in parts: as much of its longest text as fits, and a
/// `Next:` line ending in `--from <n>`. `from` starts the first one's longest
/// text at character `from`.
pub(crate) fn in_parts(mut reply: Value, key: &str, number: &str, next: &str, from: usize, budget: usize) -> Out {
    let mut items = match reply[key].take() {
        Value::Array(a) => a,
        _ => vec![],
    };
    let numbers: Vec<u64> = items.iter().filter_map(|i| i[number].as_u64()).collect();
    let first = items.first().cloned().unwrap_or(Value::Null);
    let long = longest_text(&first);
    let chars: Vec<char> = long.as_ref().map(|(_, t)| t.chars().collect()).unwrap_or_default();
    if from > 0 {
        let Some((field, _)) = &long else {
            return err("E7001", "--from reads on in the text of the first note or step named, and it has none");
        };
        if from >= chars.len() {
            return err("E7001", format!("--from {from} is past the end: its {field} has {} characters", chars.len()));
        }
        items[0] = with_part(&first, field, &chars, from, chars.len());
    }
    let rest =
        |taken: usize| if taken < items.len() { format!("Next: {next} {}\n", number_list(&numbers[taken..])) } else { String::new() };
    let render = |some: &[Value]| {
        let mut part = reply.clone();
        part[key] = json!(some);
        format!("{}\n", serde_json::to_string_pretty(&part).unwrap())
    };
    let all = render(&items);
    if items.is_empty() || all.len() <= budget {
        return Ok(within(all, budget));
    }
    // Each item's size in the reply, indented, never more than it takes: a
    // count these sizes don't fit doesn't fit, and one they fit is checked.
    let sizes: Vec<usize> = items
        .iter()
        .map(|i| {
            let s = serde_json::to_string_pretty(i).unwrap();
            s.len() + 4 * s.lines().count() + 2
        })
        .collect();
    let (mut taken, mut used) = (0, render(&[]).len());
    while taken < items.len() && used + sizes[taken] + rest(taken + 1).len() <= budget {
        used += sizes[taken];
        taken += 1;
    }
    while taken > 0 {
        let text = render(&items[..taken]) + &rest(taken);
        if text.len() <= budget {
            return Ok(text);
        }
        taken -= 1;
    }
    // The first is over the limit by itself: as much of its longest text as fits.
    if let Some((field, _)) = &long {
        let piece = |b: usize| {
            let more = if b < chars.len() { format!("Next: {next} {} --from {b}\n", number_list(&numbers)) } else { rest(1) };
            render(&[with_part(&first, field, &chars, from, b)]) + &more
        };
        let (mut lo, mut hi) = (from, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if piece(mid).len() <= budget { lo = mid } else { hi = mid - 1 }
        }
        if lo > from {
            return Ok(piece(lo));
        }
    }
    Ok(within(render(&items[..1]), budget.saturating_sub(rest(1).len())) + &rest(1))
}
/// An item's longest text field and its text: the one `--from` reads on in.
fn longest_text(item: &Value) -> Option<(String, String)> {
    item.as_object()?.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).max_by_key(|(_, t)| t.len())
}
/// `item` with its `field` cut to characters `a..b` of `text`, and a `part` saying which.
fn with_part(item: &Value, field: &str, text: &[char], a: usize, b: usize) -> Value {
    let mut item = item.clone();
    item[field] = json!(text[a..b].iter().collect::<String>());
    if a > 0 || b < text.len() {
        item["part"] = json!(format!("{field}, characters {a}..{b} of {}", text.len()));
    }
    item
}
/// `--from <n>` after a list of notes or steps: where the first one's text starts.
pub(crate) fn from_flag(rest: &[&str]) -> Result<usize, Failure> {
    match rest {
        [] => Ok(0),
        ["--from", n] => n.parse().map_err(|_| Failure("E7001 --from takes a character number, as a `Next:` line gives it".into(), 1)),
        _ => err("E7001", "after the notes or steps, only `--from <n>` may follow"),
    }
}
/// Numbers in the `3,7,10..12` form, consecutive ones as a range.
fn number_list(numbers: &[u64]) -> String {
    let mut parts: Vec<(u64, u64)> = vec![];
    for &n in numbers {
        match parts.last_mut() {
            Some(last) if n == last.1 + 1 => last.1 = n,
            _ => parts.push((n, n)),
        }
    }
    parts.iter().map(|&(a, b)| if a == b { a.to_string() } else { format!("{a}..{b}") }).collect::<Vec<_>>().join(",")
}
/// Waits until strategy run `rid`'s agent may act, taking no project lock: an
/// ended run runs nothing, and while it waits for the human only `strategy` passes.
pub fn strategy_guard(top: &Path, rid: &str, a: &[&str]) -> Result<(), Failure> {
    run_guard(top, rid, a, "strategy")
}
/// `strategy list | show | note` in strategy run `rid`, which `strategy_guard` let act.
pub fn strategy_command(top: &Path, rid: &str, a: &[&str], input: &mut dyn FnMut() -> Out, budget: usize) -> Out {
    let pretty = |v: Value| within(format!("{}\n", serde_json::to_string_pretty(&v).unwrap()), budget);
    // Ids may come in their link form (`task:<id>`); only the words that name one lose it.
    let ids = |from: usize| -> Vec<&str> { a.iter().enumerate().map(|(i, w)| if i >= from { tasks::bare_id(w) } else { w }).collect() };
    let bare = match a {
        ["strategy", "show", "run" | "note", tid, x, rest @ ..] => [&["strategy", "show", a[2], tasks::bare_id(tid), x][..], rest].concat(),
        ["strategy", "show", "run" | "note", ..] => a.to_vec(),
        ["strategy", "show", ..] => ids(3),
        ["strategy", "task" | "feature" | "milestone", id] if !id.starts_with("--") => ids(2),
        _ => a.to_vec(),
    };
    let a = bare.as_slice();
    if let ["strategy", "show", "run", tid, rid, "--failed", rest @ ..] = a {
        return if rest.is_empty() {
            Ok(pretty(strategy_run_failed(top, tid, rid)?))
        } else {
            err("E7001", "--failed takes no steps or --from; it lists every failed tool step")
        };
    }
    match a {
        ["strategy", "list"] => Ok(within(strategy_list(top, false)?, budget)),
        ["strategy", "list", "--archived"] => Ok(within(strategy_list(top, true)?, budget)),
        ["strategy", "show", "run", tid, rid] => Ok(pretty(strategy_run_show(top, tid, rid, None)?)),
        ["strategy", "show", "run", tid, rid, steps, rest @ ..] => {
            let from = from_flag(rest)?;
            in_parts(
                strategy_run_show(top, tid, rid, Some(steps))?,
                "steps",
                "step",
                &format!("strategy show run {tid} {rid}"),
                from,
                budget,
            )
        }
        ["strategy", "show", "note", tid, notes, rest @ ..] => {
            let from = from_flag(rest)?;
            in_parts(strategy_note_show(top, tid, notes)?, "notes", "note", &format!("strategy show note {tid}"), from, budget)
        }
        ["strategy", "show", kind, ids @ ..] if !ids.is_empty() => {
            let r: Result<Vec<Value>, Failure> = ids.iter().map(|id| strategy_show(top, kind, id)).collect();
            let r = r?;
            Ok(pretty(if r.len() == 1 { r[0].clone() } else { json!(r) }))
        }
        ["strategy", "note", rest @ ..] => {
            if rest.first().is_some_and(|w| w.starts_with("--")) {
                return err(
                    "E7015",
                    "nothing was sent. Resend with `command` set to just `strategy note` and the whole reply in the `text` argument",
                );
            }
            let text = if rest.is_empty() { input()? } else { rest.join(" ") };
            if text.trim().is_empty() {
                return err("E7001", "strategy note needs the reply in `text`");
            }
            // The agent sends the task server a message; the run waits for the human.
            let sent = tasks::send(top, json!({"kind":"strategy_note","run":rid,"text":text,"session":super::runs::agent_session()}))?;
            if !tasks::applied(top, &sent) {
                return Ok(format!("{}\n", tasks::QUEUED));
            }
            if tasks::rejected(top, &sent) {
                return err("E7001", REJECTED);
            }
            wait_strategy(top, rid, Some(super::delivery::wait_limit()))
        }
        ["strategy", "wait"] => wait_strategy(top, rid, Some(super::delivery::wait_limit())),
        ["strategy", kind @ ("task" | "feature" | "milestone" | "vision" | "decision"), rest @ ..] => {
            if rest.first().is_some_and(|w| w.starts_with("--")) {
                return err(
                    "E7015",
                    format!(
                        concat!(
                            "nothing was sent. Resend with `command` set to just `strategy {}` ",
                            "(and the id to edit) and the proposal in the `text` argument",
                        ),
                        kind
                    ),
                );
            }
            let id = match (*kind, rest) {
                (_, []) => None,
                ("task" | "feature" | "milestone", [id]) => Some(*id),
                _ => {
                    return usage(concat!(
                        "strategy task|feature|milestone [<id>] with the fields as JSON in `text`, ",
                        "strategy vision with the new text in `text`, or strategy decision with the entry in `text`",
                    ));
                }
            };
            let text = input()?;
            if text.trim().is_empty() {
                return err("E7001", format!("strategy {kind} needs the proposal in `text`"));
            }
            // Checked now as the request would be; applied only when the human approves.
            let question = tasks::proposal(top, rid, kind, id, &text)?;
            let sent =
                tasks::send(top, json!({"kind":"strategy_propose","run":rid,"question":question,"session":super::runs::agent_session()}))?;
            if !tasks::applied(top, &sent) {
                return Ok(format!("{}\n", tasks::QUEUED));
            }
            if tasks::rejected(top, &sent) {
                return err("E7001", REJECTED);
            }
            if let Some(run) = tasks::strategy_run(top, rid).filter(|r| r["state"] == "ended") {
                let ended = super::task_model::ended_text(&run);
                return err("E7003", format!("{ended}. Your proposal is kept in the run's notes; stop now."));
            }
            wait_strategy(top, rid, Some(super::delivery::wait_limit()))
        }
        _ => usage(concat!(
            "strategy list [--archived] | strategy show <task|feature|milestone> <id>... | ",
            "strategy show note <task> <notes> [--from <n>] | ",
            "strategy show run <task> <run> [<steps>|all] [--from <n>] or --failed | ",
            "strategy note, with the reply in `text` | strategy wait | ",
            "strategy task|feature|milestone [<id>], strategy vision or strategy decision, with the proposal in `text`",
        )),
    }
}
/// Holds a strategy run's reply until the human writes again or ends the run,
/// as `wait_discussion` does. Waiting doesn't count toward the timeout.
pub(crate) fn wait_strategy(top: &Path, rid: &str, limit: Option<Duration>) -> Out {
    wait_run(top, rid, limit, "strategy")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D-105: a reply of notes stops at a whole note and names the rest; a
    /// first note over the limit by itself comes in parts, read on with `--from`.
    #[test]
    fn a_reply_of_notes_stops_at_a_whole_note() {
        let note = |n: u64| json!({"note": n, "text": "x".repeat(300)});
        let reply = json!({"task": "t1", "notes": [note(1), note(2), note(3), note(5)]});
        let two = format!("{}\n", serde_json::to_string_pretty(&json!({"task": "t1", "notes": [note(1), note(2)]})).unwrap());
        let next = "Next: strategy show note t1 3,5\n";
        let shown = |from: usize, budget: usize| in_parts(reply.clone(), "notes", "note", "strategy show note t1", from, budget);
        assert_eq!(shown(0, two.len() + next.len()).unwrap(), two.clone() + next);
        // One byte less leaves room for one note only.
        assert!(shown(0, two.len() + next.len() - 1).unwrap().ends_with("Next: strategy show note t1 2..3,5\n"));
        // Everything fits: no `Next:` line.
        let whole = shown(0, 10_000).unwrap();
        assert!(!whole.contains("Next:") && whole.contains("\"note\": 5"), "{whole}");
        // The first note alone is over the limit: its text comes in parts.
        let cut = shown(0, 250).unwrap();
        let at: usize = cut.trim_end().rsplit("--from ").next().unwrap().parse().unwrap();
        assert!(cut.len() <= 250 && at > 0 && cut.ends_with(&format!("Next: strategy show note t1 1..3,5 --from {at}\n")), "{cut}");
        assert!(cut.contains(&format!("\"part\": \"text, characters 0..{at} of 300\"")), "{cut}");
        let on = shown(at, 10_000).unwrap();
        assert!(
            on.contains(&format!("\"part\": \"text, characters {at}..300 of 300\""))
                && on.contains(&format!("\"text\": \"{}\"", "x".repeat(300 - at))),
            "{on}"
        );
        assert!(!on.contains("Next:") && on.contains("\"note\": 5"), "{on}");
        assert!(shown(300, 10_000).unwrap_err().0.starts_with("E7001"));
        assert_eq!(from_flag(&["--from", "12"]).unwrap(), 12);
        assert!(from_flag(&["--from", "x"]).is_err() && from_flag(&["2"]).is_err());
        assert_eq!(number_list(&[3, 7, 10, 11, 12, 2]), "3,7,10..12,2");
    }

    /// A step read repeats no run header, and `--failed` lists just failed tool steps.
    #[test]
    fn a_step_read_has_one_line_of_run_header() {
        let root = crate::testing::Scratch::new();
        let log = root.join("run.jsonl");
        fs::write(
            &log,
            json!({
                "type": "item.completed",
                "item": {
                    "id": "i1",
                    "type": "mcp_tool_call",
                    "tool": "solace",
                    "arguments": {"command": "inspect a\nsubmit b"},
                    "result": {"content": [{"type": "text", "text": concat!(
                        "==== solace submit b ====\nE0108 no b\n",
                        "1 of 2 commands failed: submit b"
                    )}]},
                    "status": "failed",
                },
            })
            .to_string(),
        )
        .unwrap();
        let task = json!({
            "id": "t1", "column": "backlog",
            "runs": [{"id": "r1", "kind": "work", "state": "ended", "outcome": "finished", "model": "fake", "log": log.to_str().unwrap()}],
        });
        let root = root.with(&[(".solace/board/t1.json", &task.to_string())]);
        adopt_tasks(&root, &root).unwrap();
        let (run, steps) = super::run_with_steps(&root, "t1", "r1").unwrap();
        assert_eq!((run["id"].as_str(), steps.len()), (Some("r1"), 1));
        let full = super::strategy_run_show(&root, "t1", "r1", None).unwrap();
        assert_eq!(full["run"]["outcome"], "finished");
        let one = super::strategy_run_show(&root, "t1", "r1", Some("1")).unwrap();
        assert_eq!(one["run"], "r1 work fake finished");
        let failed = super::strategy_run_failed(&root, "t1", "r1").unwrap();
        assert_eq!(failed["steps"], json!(["1 submit b: E0108 no b"]));
        assert_eq!(super::run_header(&json!({"id":"r","kind":"work","model":"m","state":"running"})), "r work m running");
    }

    #[test]
    fn strategy_note_show_says_when_a_task_or_its_notes_are_missing() {
        let root = crate::testing::Scratch::new();
        let task = json!({"id": "t1", "column": "backlog", "notes": [], "runs": []});
        let root = root.with(&[(".solace/board/t1.json", &task.to_string())]);
        adopt_tasks(&root, &root).unwrap();
        let no_notes = super::strategy_note_show(&root, "t1", "all").unwrap_err().0;
        assert!(no_notes.starts_with("E7001") && no_notes.contains("task t1 has no notes"), "{no_notes}");
        let unknown = super::strategy_note_show(&root, "t2", "all").unwrap_err().0;
        assert!(unknown.starts_with("E7023") && unknown.contains("unknown task t2"), "{unknown}");
    }

    #[test]
    fn a_damaged_tasks_conversation_is_an_error_not_empty() {
        let task = json!({"id": "t1", "column": "backlog", "notes": [], "runs": []});
        let root = crate::testing::Scratch::new().with(&[(".solace/board/t1.json", &task.to_string())]);
        adopt_tasks(&root, &root).unwrap();
        crate::testing::damage_local_file(&root, "t1");
        let errors = [
            super::strategy_note_show(&root, "t1", "all").unwrap_err().0,
            super::run_with_steps(&root, "t1", "r1").unwrap_err().0,
            super::strategy_show(&root, "task", "t1").unwrap_err().0,
        ];
        for e in errors {
            assert!(e.contains("can't be read"), "{e}");
        }
    }


}

/// A task's run without its `log`, and its transcript's steps without token usage.
fn run_with_steps(top: &Path, tid: &str, rid: &str) -> Result<(Value, Vec<Value>), Failure> {
    let Some(t) = all_tasks(top)?.into_iter().find(|t| t["id"] == tid) else { return err("E7023", format!("unknown task {tid}")) };
    crate::board::task_model::refuse_damaged(&t)?;
    let Some(mut run) = t["runs"].as_array().and_then(|rs| rs.iter().find(|r| r["id"] == rid)).cloned() else {
        return err("E7023", format!("task {tid} has no run {rid}"));
    };
    // Token counts tell an agent nothing about the work, so they are not steps.
    let entries: Vec<Value> =
        transcript(Path::new(run["log"].as_str().unwrap_or(""))).into_iter().filter(|e| e["kind"] != "usage").collect();
    run.as_object_mut().map(|o| o.remove("log"));
    Ok((run, entries))
}

/// `strategy show run --failed`: one line for each failed tool step, with a one-line run header.
pub(super) fn strategy_run_failed(top: &Path, tid: &str, rid: &str) -> Result<Value, Failure> {
    let (run, entries) = run_with_steps(top, tid, rid)?;
    let steps: Vec<String> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e["kind"] == "tool" && e["status"] == "failed")
        .map(|(i, e)| failed_step_line(i, e))
        .collect();
    Ok(json!({"run": run_header(&run), "steps": steps}))
}

/// A run in one line: id, kind, model, then its outcome, or its state before it ends.
fn run_header(run: &Value) -> String {
    let field = |k: &str| run[k].as_str().unwrap_or("");
    let outcome = run["outcome"].as_str().or_else(|| run["state"].as_str()).unwrap_or("");
    format!("{} {} {} {}", field("id"), field("kind"), field("model"), outcome)
}

pub(super) fn start_strategy(top: PathBuf, rid: String) {
    start_workspace_agent(top, rid, strategy_brief, false);
}

/// A design run's role (Spec 15 §6, D-240).
pub(super) const DESIGN_ROLE: &str = concat!(
    "Work out a design with the human on the Design page: the interface or architecture the project should have. ",
    "A design is reference material, not code: you read it and reason about it. ",
    "The element is the primitive: a design is screens or diagrams and the elements in them, not files, modules or symbols. ",
    "An architecture design's diagram is a top-level `flow` element holding `node` and `edge` elements: ",
    "a node has a `label` and description, and an edge names the `from` and `to` nodes. ",
    "An `add` may carry an element with its children nested inside it; leave out an element's `id` and Solace gives it one, ",
    "naming it in the reply, while a reference inside the same proposal names only ids you supplied. ",
    "Every change you propose is checked and saved at once as a new version with your run as its source; there is no Accept or Reject. ",
    "Read a design with `design show <id>` before you change it: a design that gained a version since you read it is refused, ",
    "so read it again and propose again. An invalid change is refused and nothing is saved; ",
    "a change identical to the saved design saves no version. ",
    "Ground what you propose in the designs, code and decisions you read, and say plainly what is uncertain ",
    "rather than filling it in. ",
    "When something is missing, make the smallest grounded assumption, name it in one line, and ask only when ",
    "the choice changes what the human will see or risks real loss. ",
    "Keep what the human asked for separate from what you recommend; if you propose a specific solution, ",
    "say plainly that it is merely a cursory suggestion, not a prescription, and the human decides. ",
    "Don't make measurement, investigation or another step a precondition unless the human asked for it. ",
    "Keep replies conversational: use plain language, and explain any term a non-specialist may not know. ",
    "Read code with `view`, `inspect`, `refs`, `find`, `grep`, `files` and `read`, ",
    "designs with `design list` and `design show <id>`, the whole format with `design schema`, ",
    "and the plan and vision with `strategy list` and `strategy show <task|feature|milestone> <id>...` ",
    "(a task's notes with `strategy show note`, its run log with `strategy show run`); ",
    "add `--project <folder>` for a project below the root. ",
    "Propose a change with `design propose [<id>]`: the id of the design to change, or none to create one, ",
    "and the operations as a JSON object in `text`; it is alone in its call and replies at once with the saved version. ",
    "Try a change first with `design check [<id>]`: the same operations and read rule, but it saves nothing ",
    "and replies with the first refusal or a short outline of what would be added, removed, moved and changed; ",
    "it may share a call with reads. ",
    "A proposal does not wait; `design note` waits for the human. ",
    "Cite code by name (`lockdown.dispatch`), not `file:line`: line numbers move. ",
    "Name tasks, features and milestones as `task:<id>`, `feature:<id>` or `milestone:<id>`, ",
    "written bare and never inside backticks: a bare reference renders as a link with the record's title. ",
    "A human's message may carry notes: each names a design, one or more elements in it and some text. ",
    "Each element arrives with its ID, type and the elements it sits inside, top first. ",
    "The human's message is the last note. ",
    "Reply with `design note`: `command` is just `design note`, and the whole reply goes in `text`, ",
    "in short Markdown: lead with the answer, then only what the human needs to act on. ",
    "The call waits and returns the human's next message, which may already be waiting; ",
    "`design wait` keeps waiting when a call returns at its limit. ",
    "Text outside `design note` shows only in this run's live transcript on the page. ",
    "Keep replying until a call says the run has ended, then stop.",
);

/// A design run's prompt: its role, the vision, personas, decision titles and notes.
/// Kept short, and it names only the commands the run can use (D-240).
pub(super) fn design_brief(top: &Path, run: &Value, _involvement: &str, _detail: &str, _asking: &str) -> String {
    let mut out = format!(
        concat!(
            "You are designing with the human on this project's Design page. ",
            "You work only through the Solace tool: there is no shell and no file access.\n{}\n",
        ),
        DESIGN_ROLE
    );
    out += "\nThis run is about the whole Design page: it can read and propose changes to any design.\n";
    let vision = tasks::vision(top)["text"].as_str().unwrap_or("").trim().to_string();
    if !vision.is_empty() {
        out += &format!("\nVision:\n{vision}\n");
    }
    out += &super::briefs::personas_section(top);
    let own = workspace::members(top).unwrap_or_default().iter().any(|p| p == ".");
    out += &crate::decisions::section(top, "design");
    // The workspace's skills (D-27), through the designer role's kind.
    out += &skills::section_for(&[top], own.then_some(top), "design");
    let notes: Vec<String> = run["notes"]
        .as_array()
        .map(|ns| {
            ns.iter()
                .map(|n| {
                    let text = super::briefs::message_text(n).replace('\n', "\n  ");
                    format!("- {}: {}", n["author"].as_str().unwrap_or(""), text)
                })
                .collect()
        })
        .unwrap_or_default();
    if !notes.is_empty() {
        out += &format!("\nNotes so far:\n{}\n", notes.join("\n"));
    }
    match crate::design::saved_by_run(top, run["id"].as_str().unwrap_or("")) {
        Ok(saved) if saved.is_empty() => {}
        Ok(saved) => out += &format!("\nDesign changes this conversation already saved; don't make them again:\n{}\n", saved.join("\n")),
        Err(e) => {
            out += &format!(
                "\nThe design changes this conversation already saved could not be listed ({}). Read a design before changing it.\n",
                e.0
            )
        }
    }
    out
}

type Brief = fn(&Path, &Value, &str, &str, &str) -> String;

/// Runs workspace run `rid`'s agent with `brief` until it exits. It always
/// starts a fresh conversation, in a folder beside the run's log, removed after.
/// A `retry` after a server restart is logged once its agent has launched.
fn workspace_process(top: &Path, rid: &str, brief: Brief, retry: bool) -> Result<(), Failure> {
    let run = tasks::strategy::read_run_with_retry(top, rid, "run")?;
    if run["state"] == "ended" {
        return Ok(());
    }
    let config = system()?;
    let m = chosen_model(&config, &run)?;
    let timeout = config["task_timeout"].as_u64().unwrap_or(3600);
    let log = PathBuf::from(run["log"].as_str().unwrap_or(""));
    let dir = log.with_extension("");
    fs::create_dir_all(&dir)?;
    let involvement = super::setup::involvement(&config);
    let detail = super::setup::detail(&config);
    let asking = super::setup::asking(&config);
    let prompt = brief(top, &run, involvement, detail, asking);
    let session = crate::unique_id();
    super::delivery::mark_strategy_brief(top, &run, &session)?;
    let kind = run["kind"].as_str().unwrap_or(crate::board::roles::STRATEGY_RUN);
    crate::board::run_log::started(None, &run);
    let launched = spawn_agent(top, &dir, &log, &m, &prompt, &[], None, persists(&m), [kind, rid, &session], timeout);
    let supervised = launched.and_then(|mut child| {
        if retry {
            crate::board::run_log::retried(None, &run, crate::board::run_log::SERVER_RESTARTED);
        }
        let supervised =
            supervise(Watch::Strategy(top), rid, &mut child, &log, &m, false, false, Duration::from_secs(timeout), GRACEFUL_EXIT);
        // After a launch that failed, the log can still be the agent's before, already counted.
        super::tokens::agent_ended(&log, super::runs::agent_of(&m), Some(&dir), false);
        supervised
    });
    let outcome = tasks::strategy_run(top, rid).and_then(|r| r["outcome"].as_str().map(String::from));
    // An agent that replied in plain text took its turn: its reply answers like
    // a finished run, so it clears a mark the same way.
    let outcome = match &supervised {
        Err(Failure(_, REPLIED)) => Some("planned".to_string()),
        _ => outcome,
    };
    agents::after_run(&m, &log, run["started"].as_u64().unwrap_or(0), outcome.as_deref());
    if let Some(ended) = tasks::strategy_run(top, rid).filter(|r| r["state"] == "ended") {
        crate::board::run_log::ended(None, &ended);
    }
    if dir.exists() {
        super::claude_sign_in::remove_run_folder(&dir, None, rid)?;
    }
    supervised.map(drop)
}

/// Launches a workspace run's agent on its own thread.
fn start_workspace_agent(top: PathBuf, rid: String, brief: Brief, retry: bool) {
    std::thread::spawn(move || run_workspace_agents(&top, &rid, brief, retry));
}

/// Launches design run `rid`'s agent (D-240) on its own thread.
pub(super) fn start_design(top: PathBuf, rid: String) {
    start_workspace_agent(top, rid, design_brief, false);
}

/// Waits until design run `rid`'s agent may act, taking no project lock.
pub(crate) fn design_guard(top: &Path, rid: &str, a: &[&str]) -> Result<(), Failure> {
    run_guard(top, rid, a, "design")
}

fn run_guard(top: &Path, rid: &str, a: &[&str], kind: &str) -> Result<(), Failure> {
    loop {
        let run = tasks::strategy::read_run_with_retry(top, rid, &format!("{kind} run"))?;
        if run["state"] == "ended" {
            // A late proposal is still sent, so the run's notes keep it.
            if kind == "strategy" && matches!(a, ["strategy", "task" | "feature" | "milestone" | "vision" | "decision", ..]) {
                return Ok(());
            }
            return err("E7003", format!("{}. Stop now.", super::task_model::ended_text(&run)));
        }
        super::runs::refuse_replaced_agent(&run)?;
        if run["state"] == "waiting" && a.first() != Some(&kind) {
            if !tasks::serving(top) {
                return err("E7003", "the run waits for the human and no board server is running; stop now");
            }
            if crate::board::delivery::pending_strategy_reply(&run) {
                return err("E7003", format!("the human replied; call `{kind} wait` to receive it"));
            }
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        return Ok(());
    }
}

/// Holds a design run's reply until the human writes again or ends the run.
pub(crate) fn wait_design(top: &Path, rid: &str, limit: Option<Duration>) -> Out {
    wait_run(top, rid, limit, "design")
}

fn wait_run(top: &Path, rid: &str, limit: Option<Duration>, kind: &str) -> Out {
    let started = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        // No server, so the human can't reply: return rather than wait forever.
        if !tasks::serving(top) {
            return err("E7003", "the board server stopped while waiting");
        }
        if limit.is_some_and(|limit| started.elapsed() > limit) {
            return Ok(if kind == "strategy" {
                super::delivery::WAIT_AGAIN.into()
            } else {
                format!("Still waiting for the human. Call `{kind} wait` to keep waiting; it sends nothing.\n")
            });
        }
        let run = tasks::strategy::read_run_with_retry(top, rid, &format!("{kind} run"))?;
        if run["state"] == "ended" {
            return Ok(format!("The {kind} run has ended. Stop now, without further calls.\n"));
        }
        super::runs::refuse_replaced_agent(&run)?;
        if let Some(reply) = super::delivery::claim_strategy_reply(top, rid)? {
            return Ok(reply);
        }
    }
}

/// `design note | wait | propose | check` in design run `rid`, which `design_guard` let act.
pub(crate) fn design_command(top: &Path, rid: &str, a: &[&str], input: &mut dyn FnMut() -> Out) -> Out {
    match a {
        ["design", "note", rest @ ..] => {
            if rest.first().is_some_and(|w| w.starts_with("--")) {
                return err(
                    "E7015",
                    "nothing was sent. Resend with `command` set to just `design note` and the whole reply in the `text` argument",
                );
            }
            let text = if rest.is_empty() { input()? } else { rest.join(" ") };
            if text.trim().is_empty() {
                return err("E7001", "design note needs the reply in `text`");
            }
            // The agent sends the task server a message; the run waits for the human.
            let sent = tasks::send(top, json!({"kind":"strategy_note","run":rid,"text":text,"session":super::runs::agent_session()}))?;
            if !tasks::applied(top, &sent) {
                return Ok(format!("{}\n", tasks::QUEUED));
            }
            if tasks::rejected(top, &sent) {
                return err("E7001", REJECTED);
            }
            wait_design(top, rid, Some(super::delivery::wait_limit()))
        }
        ["design", action, rest @ ..] if matches!(*action, "propose" | "check") => {
            let name = *action;
            if rest.first().is_some_and(|w| w.starts_with("--")) {
                return err(
                    "E7015",
                    format!(
                        "nothing was sent. Resend with `command` set to just `design {name}` \
                         (and the id to change) and the operations in the `text` argument",
                    ),
                );
            }
            let id = match rest {
                [] => None,
                [only] => Some(only.strip_prefix("design:").unwrap_or(*only)),
                _ => return usage(format!("design {name} [<id>] with the operations as JSON in `text`")),
            };
            let text = input()?;
            if text.trim().is_empty() {
                return err("E7001", format!("design {name} needs the operations in `text`"));
            }
            let reply = if name == "check" {
                tasks::strategy::design_check(top, rid, id, &text)?
            } else {
                // Each change is checked and saved as a version now; there is no
                // Accept or Reject.
                tasks::strategy::design_proposal(top, rid, id, &text)?
            };
            Ok(format!("{reply}\n"))
        }
        ["design", "wait"] => wait_design(top, rid, Some(super::delivery::wait_limit())),
        _ => usage(concat!(
            "design note, with the reply in `text` | design wait | design propose [<id>] | ",
            "design check [<id>], with the operations in `text`",
        )),
    }
}

/// Launches notes run `rid`'s agent on its own thread.
pub(super) fn start_notes(top: PathBuf, rid: String) {
    start_workspace_agent(top, rid, notes_brief, false);
}

/// A notes run's prompt: the release, the draft already saved, and how to save it.
pub(super) fn notes_brief(top: &Path, run: &Value, _involvement: &str, _detail: &str, _asking: &str) -> String {
    let version = run["context"]["id"].as_str().unwrap_or("");
    let saved = crate::releases::saved(top, version);
    let draft = saved.as_ref().and_then(|n| n["text"].as_str()).unwrap_or("");
    format!(
        concat!(
            "You are drafting release notes for release {version} on the Build page. ",
            "You work only through the Solace tool: there is no shell and no file access.\n",
            "Read code with `view`, `inspect`, `refs`, `find`, `grep`, `files` and `read` ",
            "(`--project <folder>` for a project below the root). ",
            "The draft below is already saved from the work completed since the previous release. ",
            "Review it and save your version with `notes draft`, its Markdown in `text`. ",
            "Keep one entry per task, written `[title](task:<id>)`, under its feature's title, ",
            "and add no work the draft does not list.\n\nThe draft as saved:\n{draft}\n"
        ),
        version = version,
        draft = draft
    )
}

/// Waits until notes run `rid`'s agent may act, taking no project lock.
pub(super) fn notes_guard(top: &Path, rid: &str, a: &[&str]) -> Result<(), Failure> {
    run_guard(top, rid, a, crate::board::roles::NOTES_RUN)
}

/// `notes draft` in notes run `rid`, which `notes_guard` let act.
pub(super) fn notes_command(top: &Path, rid: &str, a: &[&str], input: &mut dyn FnMut() -> Out) -> Out {
    match a {
        ["notes", "draft", rest @ ..] => {
            if rest.first().is_some_and(|w| w.starts_with("--")) {
                return err(
                    "E7015",
                    "nothing was sent. Resend with `command` set to just `notes draft` and the Markdown in the `text` argument",
                );
            }
            let text = if rest.is_empty() { input()? } else { rest.join(" ") };
            if text.trim().is_empty() {
                return err("E7001", "notes draft needs the Markdown in `text`");
            }
            let Some(run) = tasks::strategy_run(top, rid) else { return err("E7023", format!("unknown notes run {rid}")) };
            let Some(version) = run["context"]["id"].as_str() else { return err("E7023", "the notes run names no release") };
            crate::releases::save_draft(top, version, &text)?;
            crate::tasks::strategy::update_run(top, rid, |run| {
                crate::tasks::strategy::end_strategy(run, "finished");
                Ok(())
            })?;
            Ok(format!("Saved the draft for release {version}.\n"))
        }
        _ => usage("notes draft, with the release notes as Markdown in `text`"),
    }
}

/// Launches system review run `rid`'s agent on its own thread.
pub(super) fn start_system_review(top: PathBuf, rid: String) {
    start_workspace_agent(top, rid, crate::system_reviews::brief, false);
}

/// Waits until system review run `rid`'s agent may act, taking no project lock.
pub(super) fn system_review_guard(top: &Path, rid: &str, a: &[&str]) -> Result<(), Failure> {
    run_guard(top, rid, a, "review")
}

/// Goes on with conversation `run` after a server restart. With `retry`, its
/// first agent takes up the message the restart interrupted.
pub(super) fn resume_conversation(top: PathBuf, run: &Value, retry: bool) {
    let brief = if run["kind"] == crate::board::roles::DESIGN_RUN { design_brief } else { strategy_brief };
    start_workspace_agent(top, run["id"].as_str().unwrap_or("").to_string(), brief, retry);
}

/// Runs a workspace run's agents until it ends, waiting for the human
/// first when it is their turn. A plain-text reply is the agent's turn: a
/// fresh agent, briefed with every note, takes the next one. Only the first
/// agent can be a `retry` of a message a server restart interrupted.
fn run_workspace_agents(top: &Path, rid: &str, brief: Brief, mut retry: bool) {
    let result = (|| loop {
        if tasks::strategy::read_run_with_retry(top, rid, "run")?["state"] == "waiting" {
            wait_strategy(top, rid, None)?;
        }
        match workspace_process(top, rid, brief, std::mem::take(&mut retry)) {
            Err(Failure(_, REPLIED)) => {}
            done => return done,
        }
    })();
    if let Err(e) = result {
        let _ = Watch::Strategy(top).fail(rid, &e.0, crate::board::run_log::RunFailure::Solace);
    }
    if let Some(run) = tasks::strategy_run(top, rid).filter(|r| r["state"] == "ended") {
        let m = system().and_then(|config| chosen_model(&config, &run)).unwrap_or_default();
        super::run_usage::ended(top, &[run], 0, &m);
    }
}
