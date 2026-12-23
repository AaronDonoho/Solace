//! The usage record (D-266 points 9 and 10): which parts of Solace are used on
//! this computer, kept in the log's folder and never sent anywhere. Each month
//! is a file of JSON lines, one for each use, with its day, the Solace version
//! and the workspace's random label. The first line says since when it records.
//! An entry holds only words Solace itself defines, numbers and a model's name.
//! A use that can't be recorded is dropped: recording never fails or blocks
//! the work it records.

use crate::failure::Failure;
use crate::{error_log, jsonx};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The months kept, the current one included: a month and the same one a year before.
const MONTHS: i32 = 14;

/// The bytes the whole record holds before its oldest month is dropped.
const LIMIT: u64 = 64 << 20;

/// The refusals in a row that show someone is stuck.
const REFUSALS: u32 = 3;

/// The shell's pages, by element, and the name each is recorded by.
pub(crate) const PAGES: [(&str, &str); 9] = [
    ("solace-migration", "workspace"),
    ("solace-strategy", "strategy"),
    ("solace-design", "design"),
    ("solace-board", "board"),
    ("solace-contracts", "contracts"),
    ("solace-system-review", "system review"),
    ("solace-delivery", "delivery"),
    ("solace-knowledgebase", "knowledgebase"),
    ("solace-settings", "settings"),
];

/// How often in a row each workspace's actions were refused.
static REFUSED: Mutex<Option<HashMap<(PathBuf, String), u32>>> = Mutex::new(None);

/// One writer at a time for a workspace's own file; one server serves each.
static WORKSPACE: Mutex<()> = Mutex::new(());

/// Records `entry`, a JSON object, for the workspace `top`.
pub(crate) fn record(top: &Path, entry: Value) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(dir) = folder() else { return };
        let _ = append(&dir, &crate::decisions::today(), label(top), entry);
    }));
}

/// The record's folder; none in a test that names no log folder.
fn folder() -> Option<PathBuf> {
    error_log::folder().map(|log| log.join("usage"))
}

/// Appends one whole line in a single write, so writers in other processes
/// never split it, then drops the months past the limits. It starts a new line
/// after one a crash cut short. Writers at the same moment can leave an empty
/// line, which readers skip.
fn append(dir: &Path, day: &str, workspace: Option<String>, mut entry: Value) -> std::io::Result<()> {
    entry["day"] = json!(day);
    entry["workspace"] = json!(workspace);
    entry["version"] = json!(env!("CARGO_PKG_VERSION"));
    fs::create_dir_all(dir)?;
    let month = day.get(..7).unwrap_or(day);
    let mut file = fs::OpenOptions::new().create(true).read(true).append(true).open(dir.join(format!("{month}.jsonl")))?;
    let start = if cut_short(&mut file)? { "\n" } else { "" };
    file.write_all(format!("{start}{entry}\n").as_bytes())?;
    drop_old(dir, month);
    Ok(())
}

/// Drops the months too old to keep, then the oldest while the record is over
/// its limit; never the current one.
fn drop_old(dir: &Path, current: &str) {
    let mut months: Vec<(String, u64)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| Some((f.file_name().to_str()?.strip_suffix(".jsonl")?.to_string(), f.metadata().ok()?.len())))
        .filter(|(month, _)| month.as_str() < current)
        .collect();
    months.sort();
    let size = fs::metadata(dir.join(format!("{current}.jsonl"))).map_or(0, |m| m.len());
    let mut total = size + months.iter().map(|(_, len)| len).sum::<u64>();
    for (month, len) in months {
        let old = month_number(&month).zip(month_number(current)).is_some_and(|(then, now)| now - then >= MONTHS);
        if old || total > LIMIT {
            let _ = fs::remove_file(dir.join(format!("{month}.jsonl")));
            total -= len;
        }
    }
}

/// `2026-12` as a count of months.
fn month_number(month: &str) -> Option<i32> {
    let (year, month) = month.split_once('-')?;
    Some(year.parse::<i32>().ok()? * 12 + month.parse::<i32>().ok()?)
}

/// Changes what a workspace keeps for its own use, out of git and apart from
/// the record; none where Solace keeps nothing yet.
fn with_workspace<T>(top: &Path, change: impl FnOnce(&mut Value) -> T) -> Option<T> {
    let _writing = WORKSPACE.lock().unwrap_or_else(|e| e.into_inner());
    let path = top.join(".solace/usage.json");
    if !path.parent()?.is_dir() {
        return None;
    }
    let before = jsonx::read_opt(&path).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut kept = before.clone();
    let out = change(&mut kept);
    if kept != before {
        jsonx::write_pretty(&path, &kept).ok()?;
    }
    Some(out)
}

/// The workspace's label: random, so it says nothing of its name or path.
fn label(top: &Path) -> Option<String> {
    with_workspace(top, |kept| {
        if !kept["label"].is_string() {
            kept["label"] = json!(crate::unique_id());
        }
        kept["label"].as_str().map(String::from)
    })?
}

/// When the workspace's questions were last checked, moved on to `now`; none
/// the first time, and while nothing is recorded.
pub(crate) fn questions_checked(top: &Path, now: u64) -> Option<u64> {
    folder()?;
    with_workspace(top, |kept| {
        let last = kept["questionsChecked"].as_u64();
        kept["questionsChecked"] = json!(now);
        last
    })?
}

/// Records the human showing the page whose element is `element`; false for no page of the shell.
pub(crate) fn page_shown(top: &Path, element: &str) -> bool {
    let Some((_, name)) = PAGES.iter().find(|(e, _)| *e == element) else { return false };
    record(top, json!({"event": "page", "page": name}));
    true
}

/// Records a sign that someone is stuck, in the action it shows in when it is one.
pub(crate) fn stuck(top: &Path, sign: &str, action: Option<&str>) {
    let mut entry = json!({"event": "stuck", "sign": sign});
    if let Some(action) = action {
        entry["action"] = json!(action);
    }
    record(top, entry);
}

/// Records a request's action as done, or as refused with its error code.
pub(crate) fn acted(top: &Path, action: Option<String>, refusal: Option<&Failure>) {
    let Some(action) = action.filter(|_| folder().is_some()) else { return };
    let key = (top.to_path_buf(), action.clone());
    let Some(refusal) = refusal else {
        in_a_row(|refused| refused.remove(&key));
        return record(top, json!({"event": "action", "action": action}));
    };
    let times = in_a_row(|refused| {
        let times = refused.entry(key).or_default();
        *times += 1;
        *times
    });
    record(top, json!({"event": "refused", "action": action, "code": error_log::code(&refusal.0)}));
    if times == REFUSALS {
        stuck(top, "action refused repeatedly", Some(&action));
    }
}

fn in_a_row<T>(change: impl FnOnce(&mut HashMap<(PathBuf, String), u32>) -> T) -> T {
    change(REFUSED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// The action a request asks for, in the record's own words; none for a read,
/// and for a message or an answer, which are recorded as talk with an agent.
pub(crate) fn action(method: &str, url: &str, body: &Value) -> Option<String> {
    let path = url.split('?').next().unwrap_or("");
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    if method == "GET" {
        return None;
    }
    if let ("POST", ["tasks", _, "actions"]) = (method, parts.as_slice()) {
        return Some(format!("task: {}", task_action(body["action"].as_str().unwrap_or(""))));
    }
    let found = ACTIONS.iter().find(|(m, path, _)| (*m == "*" || *m == method) && path_matches(path, &parts));
    found.map(|(_, _, name)| name.to_string())
}

/// A task action's name, or `other` for one a project defines, whose name is the project's own.
fn task_action(name: &str) -> &str {
    if own_task_actions().iter().any(|own| own == name) { name } else { "other" }
}

/// Every entry recorded, oldest first. Only an empty line is skipped: a damaged one fails.
#[cfg(test)]
pub(crate) fn recorded() -> Vec<Value> {
    let mut months: Vec<PathBuf> = fs::read_dir(folder().unwrap()).into_iter().flatten().flatten().map(|f| f.path()).collect();
    months.sort();
    let text: String = months.iter().map(|m| fs::read_to_string(m).unwrap()).collect();
    text.lines().filter(|line| !line.is_empty()).map(|line| serde_json::from_str(line).unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;

    fn workspace() -> Scratch {
        let top = Scratch::new();
        fs::create_dir_all(top.join(".solace")).unwrap();
        top
    }

    #[test]
    fn an_earlier_month_is_kept_after_heavy_use_and_says_since_when() {
        let dir = Scratch::new();
        let page = || json!({"event": "page", "page": "board"});
        append(&dir, "2025-11-30", None, page()).unwrap();
        append(&dir, "2025-12-05", None, page()).unwrap();
        (0..20_000).for_each(|_| append(&dir, "2026-12-22", None, page()).unwrap());
        let read = |month: &str| fs::read_to_string(dir.join(format!("{month}.jsonl"))).unwrap_or_default();
        assert_eq!(read("2026-12").lines().count(), 20_000);
        assert_eq!(read("2025-11").lines().count(), 1);
        append(&dir, "2027-01-01", None, page()).unwrap();
        assert_eq!(read("2025-11"), "");
        let first: Value = serde_json::from_str(read("2025-12").lines().next().unwrap()).unwrap();
        assert_eq!(first["day"], "2025-12-05");
    }

    #[test]
    fn the_oldest_month_goes_first_when_the_record_is_full() {
        let dir = Scratch::new();
        for month in ["2026-10", "2026-11"] {
            fs::File::create(dir.join(format!("{month}.jsonl"))).unwrap().set_len(LIMIT / 2 + 1).unwrap();
        }
        append(&dir, "2026-12-22", None, json!({"event": "page"})).unwrap();
        let left = |month: &str| dir.join(format!("{month}.jsonl")).exists();
        assert_eq!([left("2026-10"), left("2026-11"), left("2026-12")], [false, true, true]);
    }

    #[test]
    fn many_writers_at_once_lose_no_use() {
        let (dir, top) = (Scratch::new(), workspace());
        let (log, top) = (dir.join("log"), top.to_path_buf());
        std::thread::scope(|s| {
            for _ in 0..16 {
                s.spawn(|| error_log::with_log(&log, || (0..500).for_each(|_| assert!(page_shown(&top, "solace-board")))));
            }
        });
        let entries = error_log::with_log(&log, recorded);
        assert_eq!(entries.len(), 8000);
        assert!(entries.iter().all(|e| e["workspace"] == entries[0]["workspace"] && e["workspace"].is_string()));
    }

    #[test]
    fn each_workspace_keeps_its_own_label() {
        let (dir, one, two) = (Scratch::new(), workspace(), workspace());
        let entries = error_log::with_log(&dir.join("log"), || {
            [&one, &two, &one].into_iter().for_each(|top| assert!(page_shown(top, "solace-design")));
            recorded()
        });
        assert!(entries[0]["workspace"].is_string());
        assert_eq!(entries[0]["workspace"], entries[2]["workspace"]);
        assert_ne!(entries[0]["workspace"], entries[1]["workspace"]);
    }

    #[test]
    fn three_refusals_in_a_row_are_a_sign_of_being_stuck() {
        let (dir, top) = (Scratch::new(), workspace());
        let refusal = Failure("E7003 a build of my-secret is running".into(), 1);
        let entries = error_log::with_log(&dir.join("log"), || {
            for refused in [true, true, false, true, true, true, true] {
                acted(&top, Some("start build".into()), refused.then_some(&refusal));
            }
            recorded()
        });
        let events: Vec<&str> = entries.iter().filter_map(|e| e["event"].as_str()).collect();
        assert_eq!(events, ["refused", "refused", "action", "refused", "refused", "refused", "stuck", "refused"]);
        assert_eq!((&entries[0]["code"], &entries[6]["action"]), (&json!("E7003"), &json!("start build")));
        assert!(!json!(entries).to_string().contains("my-secret"));
    }

    #[test]
    fn a_projects_own_action_and_an_unknown_page_are_not_named() {
        let named = |name: &str| action("POST", "/tasks/t1/actions", &json!({"action": name})).unwrap();
        assert_eq!([named("assign"), named("stop"), named("ship-acme")], ["task: assign", "task: stop", "task: other"]);
        assert!(!page_shown(Path::new("/"), "acme"));
    }

    #[test]
    fn a_line_cut_short_spoils_only_itself() {
        let dir = Scratch::new();
        let entry = || json!({"event": "page", "page": "board"});
        append(&dir, "2026-01-02", None, entry()).unwrap();
        let month = dir.join("2026-01.jsonl");
        let first = fs::read_to_string(&month).unwrap();
        fs::write(&month, format!("{first}{{\"half")).unwrap();
        append(&dir, "2026-01-02", None, entry()).unwrap();
        assert_eq!(fs::read_to_string(&month).unwrap(), format!("{first}{{\"half\n{first}"));
    }

    #[test]
    fn a_repeat_and_a_task_sent_back_are_signs_of_being_stuck() {
        let (dir, top) = (Scratch::new(), workspace());
        let run = |kind: &str, outcome: &str, failed: bool| json!({"kind": kind, "outcome": outcome, "failed": failed});
        let work = run("work", "finished", false);
        let review = run("review", "reviewed", false);
        let signs = |earlier: &[Value], kind: &str| {
            let dir = dir.join(crate::unique_id());
            let entries = error_log::with_log(&dir, || {
                crate::board::run_usage::starting(&top, earlier, kind);
                recorded()
            });
            entries.iter().map(|e| e["sign"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        let repeated = ["run repeated after it failed or was stopped"];
        assert_eq!(signs(&[run("work", "words of the agent", true)], "work"), repeated);
        assert_eq!(signs(&[run("work", "stopped", false)], "work"), repeated);
        assert!(signs(&[run("work", "stopped", false)], "review").is_empty());
        assert!(signs(&[work.clone(), review.clone()], "work").is_empty());
        assert_eq!(signs(&[work.clone(), review.clone(), work.clone(), review.clone()], "work"), ["task sent back after several reviews"]);
        assert!(signs(&[work.clone(), review.clone(), work, review], "review").is_empty());
    }

    /// A question nobody ever answers is counted once, a day after it was
    /// asked; one answered, or asked of a conversation that ended, never is.
    #[test]
    fn a_question_unanswered_for_a_day_is_counted_once() {
        use crate::board::run_usage::late_questions;
        const DAY: u64 = 24 * 60 * 60;
        let p = crate::testing::project(&[("src/app.gleam", "pub fn f() { 1 }\n")]);
        let entries = error_log::with_log(&p.root.join("error-log"), || {
            let s = crate::board::open(&p.root).unwrap();
            let mut t = crate::board::server::api(&s.root, "POST", "/tasks", json!({"title": "One"})).unwrap();
            t["questions"] = json!([
                {"id": "q1", "text": "Which?", "time": 1000},
                {"id": "q2", "text": "And?", "time": 1000, "answer": "yes"}
            ]);
            crate::tasks::put(&s, &t).unwrap();
            for (id, state) in [("r1", "waiting"), ("r2", "ended")] {
                let run = json!({"id": id, "kind": "strategy", "state": state, "started": 1, "notes": [],
                    "questions": [{"id": "q3", "text": "Create?", "time": 1000}]});
                crate::tasks::strategy::put_run(&p.root, &run).unwrap();
            }
            for now in [1000, 1000 + DAY - 1, 1000 + DAY, 1000 + DAY + 1, 1000 + 3 * DAY] {
                late_questions(&p.root, now);
            }
            recorded()
        });
        let signs: Vec<&Value> = entries.iter().filter(|e| e["event"] == "stuck").map(|e| &e["sign"]).collect();
        assert_eq!(signs, [&json!("question unanswered for a day"); 2]);
    }

    /// A failed run's outcome is the agent's words, and a local model is
    /// named by its file: neither the words nor the folder are kept.
    #[test]
    fn an_ended_run_keeps_no_words_of_its_agent() {
        let (dir, top) = (Scratch::new(), workspace());
        let run = json!({"id": "r1", "kind": "work", "outcome": "could not open my-secret", "failed": true, "started": 10, "ended": 25,
            "log": top.join("r1.jsonl")});
        let model = json!({"id": "my-label", "agent": "claude", "model": "/home/someone/models/local.gguf"});
        let entries = error_log::with_log(&dir.join("log"), || {
            crate::board::run_usage::ended(&top, &[run.clone(), run], 1, &model);
            recorded()
        });
        let e = &entries[0];
        assert_eq!((&e["outcome"], &e["model"], &e["seconds"]), (&json!("failed"), &json!("local.gguf"), &json!(15)));
        assert_eq!((&e["repeated"], &e["tokens"]["input"]), (&json!(true), &Value::Null));
        assert!(["my-secret", "my-label", "someone"].iter().all(|word| !e.to_string().contains(word)), "{e}");
    }

    #[test]
    fn an_empty_line_is_no_use() {
        let (dir, top) = (Scratch::new(), workspace());
        let entries = error_log::with_log(&dir.join("log"), || {
            assert!(page_shown(&top, "solace-board"));
            let month = fs::read_dir(folder().unwrap()).unwrap().next().unwrap().unwrap().path();
            let first = fs::read_to_string(&month).unwrap();
            fs::write(&month, format!("{first}\n")).unwrap();
            assert!(page_shown(&top, "solace-design"));
            recorded()
        });
        assert_eq!(entries.iter().map(|e| &e["page"]).collect::<Vec<_>>(), [&json!("board"), &json!("design")]);
    }
}

/// Whether the last line of `file` has no end.
fn cut_short(file: &mut fs::File) -> std::io::Result<bool> {
    if file.metadata()?.len() == 0 {
        return Ok(false);
    }
    let mut last = [0];
    std::io::Seek::seek(file, std::io::SeekFrom::End(-1))?;
    std::io::Read::read_exact(file, &mut last)?;
    Ok(last != *b"\n")
}

/// The requests counted as actions: method, path and the action's name. `*` is
/// any method or path part, `/..` any further parts, and the first match counts.
const ACTIONS: &[(&str, &str, &str)] = &[
    ("POST", "tasks", "create task"),
    ("PATCH", "tasks/*", "edit task"),
    ("POST", "tasks/*/scope", "change task projects"),
    ("POST", "tasks/*/archive", "archive task"),
    ("POST", "tests", "run contract tests"),
    ("POST", "builds", "start build"),
    ("POST", "builds/*/cancel", "cancel build"),
    ("POST", "builds/*/steps/*/task", "file failed build step"),
    ("POST", "releases/*/notes", "ask for release notes"),
    ("POST", "releases/*/notes/approve", "approve release notes"),
    ("POST", "releases/*/notes/reject", "reject release notes"),
    ("POST", "designs/*/edit", "save design"),
    ("POST", "designs/*/restore", "restore design"),
    ("POST", "designs/*/rename", "rename design"),
    ("POST", "designs/*/undo", "undo design deletion"),
    ("DELETE", "designs/*", "delete design"),
    ("POST", "system-reviews", "start system review"),
    ("POST", "system-reviews/schedules", "add review schedule"),
    ("PUT", "system-reviews/schedules/*", "change review schedule"),
    ("DELETE", "system-reviews/schedules/*", "remove review schedule"),
    ("POST", "system-reviews/missed/*/run", "answer missed review"),
    ("POST", "system-reviews/missed/*/skip", "answer missed review"),
    ("POST", "strategy/runs", "start strategy conversation"),
    ("POST", "strategy/runs/*/end", "end strategy conversation"),
    ("POST", "design/runs", "start design conversation"),
    ("POST", "design/runs/*/end", "end design conversation"),
    ("PUT", "vision", "change vision"),
    ("POST", "features", "add feature"),
    ("*", "features/..", "change feature"),
    ("POST", "milestones", "add milestone"),
    ("*", "milestones/..", "change milestone"),
    ("*", "personas/..", "change personas"),
    ("POST", "agent-settings", "change agent settings"),
    ("POST", "role-models", "change role models"),
    ("POST", "models/try-again", "try model again"),
    ("POST", "models", "change models"),
    ("DELETE", "models/*", "change models"),
    ("POST", "languages", "change languages"),
    ("POST", "skills", "change skills"),
    ("DELETE", "skills/*", "change skills"),
    ("PUT", "build/settings", "change build settings"),
    ("POST", "setup/install", "install tool"),
    ("POST", "projects", "add project"),
    ("POST", "projects/new", "create project"),
    ("DELETE", "projects/*", "remove project"),
    ("POST", "migration/*", "migrate"),
];

/// Whether a request's path `parts` fit an `ACTIONS` path.
fn path_matches(path: &str, parts: &[&str]) -> bool {
    let (path, open) = path.strip_suffix("/..").map_or((path, false), |start| (start, true));
    let wanted: Vec<&str> = path.split('/').collect();
    let long_enough = if open { parts.len() >= wanted.len() } else { parts.len() == wanted.len() };
    long_enough && wanted.iter().zip(parts).all(|(want, part)| *want == "*" || want == part)
}

/// The task actions Solace itself defines.
fn own_task_actions() -> Vec<String> {
    let workflow = crate::board::task_model::workflow(&toml::Value::Table(toml::Table::new())).unwrap_or_default();
    let defined = workflow["actions"].as_object().into_iter().flatten().map(|(name, _)| name.clone());
    ["pause", "resume", "discuss", "stop", "end_discussion"].map(String::from).into_iter().chain(defined).collect()
}

/// Every action the record can name, each once.
pub(crate) fn action_names() -> Vec<String> {
    let mut names: Vec<String> = ACTIONS.iter().map(|(_, _, name)| name.to_string()).collect();
    names.extend(own_task_actions().iter().map(|name| format!("task: {name}")));
    crate::unique(&mut names);
    names
}

/// Hands every entry recorded to `each`, the oldest month first. An empty line
/// and a damaged one are skipped.
pub(crate) fn each_entry(mut each: impl FnMut(&Value)) -> std::io::Result<()> {
    let Some(dir) = folder().filter(|dir| dir.exists()) else { return Ok(()) };
    let mut months = fs::read_dir(dir)?.map(|f| Ok(f?.path())).collect::<std::io::Result<Vec<PathBuf>>>()?;
    months.retain(|month| month.extension().is_some_and(|e| e == "jsonl"));
    months.sort();
    for month in months {
        let file = match fs::File::open(month) {
            // A writer dropped the month since the folder was listed.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            file => file?,
        };
        for line in std::io::BufRead::split(std::io::BufReader::new(file), b'\n') {
            if let Ok(entry) = serde_json::from_slice(&line?) {
                each(&entry);
            }
        }
    }
    Ok(())
}
