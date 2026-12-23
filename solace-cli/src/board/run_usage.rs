//! What the usage record (D-266 point 9) keeps of runs and of talk with
//! agents: how a run ended and its tokens, and that a message, question or
//! answer passed, never its words.

use crate::board::roles::for_run;
use crate::board::run_log::SERVER_RESTARTED;
use crate::board::runs::agent_of;
use crate::board::task_model::{all_tasks, column, flow};
use crate::board::{setup, tokens};
use crate::usage::{questions_checked, record, stuck};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The outcomes Solace itself gives a run that didn't fail.
const OUTCOMES: [&str; 8] = ["finished", "reported", "reviewed", "discussed", "planned", "stopped", "completed", "reverted"];

/// What a proposal can be about.
const PROPOSALS: [&str; 7] = ["decision", "vision", "task", "feature", "milestone", "persona", "design"];

/// How long a question waits before it is a sign that someone is stuck.
const LATE: u64 = 24 * 60 * 60;

const CHECK_EVERY: Duration = Duration::from_secs(300);

/// How `run` ended. A failed run's outcome holds the agent's words, so it is only `failed`.
fn outcome(run: &Value) -> &'static str {
    let said = run["outcome"].as_str().unwrap_or("");
    if said == SERVER_RESTARTED {
        return SERVER_RESTARTED;
    }
    if run["failed"] == true || !run["reason"].is_null() {
        return "failed";
    }
    OUTCOMES.into_iter().find(|o| *o == said).unwrap_or("other")
}

/// The model's own name; for one named by its file, only the file's name.
pub(crate) fn model_name(name: &str) -> &str {
    let drive = name.get(1..3) == Some(":/");
    let address = name.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("file:"));
    let path = drive || address || name.starts_with(['/', '~', '.']) || name.contains('\\');
    if path { name.rsplit(['/', '\\']).next().unwrap_or("") } else { name }
}

/// The configured model `run` was started on; null when it is gone.
fn configured(run: &Value) -> Value {
    setup::system().and_then(|config| setup::model(&config, run["model"].as_str().unwrap_or(""))).unwrap_or_default()
}

/// Records run `i` of `runs`, a task's runs in order or one workspace run,
/// which has ended on model `m`, and returns what it took.
pub(crate) fn ended(top: &Path, runs: &[Value], i: usize, m: &Value) -> Value {
    let run = &runs[i];
    let (used, resumed) = tokens::run_used(Path::new(run["log"].as_str().unwrap_or("")));
    let agent = ["codex", "claude"].into_iter().find(|a| !m.is_null() && *a == agent_of(m)).unwrap_or("other");
    let took = took(run, m, used);
    let entry = json!({
        "event": "run",
        "kind": kind(run),
        "agent": agent,
        "model": took["model"],
        "effort": run["effort"],
        "outcome": outcome(run),
        "seconds": run["ended"].as_u64().zip(run["started"].as_u64()).map(|(end, start)| end.saturating_sub(start)),
        "repeated": runs[..i].iter().any(|r| r["kind"] == run["kind"]),
        "resumed": resumed,
        "tokens": took["tokens"],
    });
    record(top, entry);
    took
}

/// Counts what `run`'s agent had used when a server restart cut it off.
pub(crate) fn interrupted(run: &Value) {
    let resumable = matches!(run["kind"].as_str(), Some("investigate" | "work"));
    tokens::agent_interrupted(Path::new(run["log"].as_str().unwrap_or("")), agent_of(&configured(run)), resumable);
}

/// Records run `i` of `runs`, which a server restart ended, and returns what it took.
pub(crate) fn ended_by_restart(top: &Path, runs: &[Value], i: usize) -> Value {
    let mut runs = runs.to_vec();
    interrupted(&runs[i]);
    runs[i]["outcome"] = json!(SERVER_RESTARTED);
    ended(top, &runs, i, &configured(&runs[i]))
}

/// Records what starting a run of `kind` after `earlier`, its task's runs,
/// shows of being stuck.
pub(crate) fn starting(top: &Path, earlier: &[Value], kind: &str) {
    let unfinished = |r: &Value| r["failed"] == true || r["outcome"] == "stopped";
    if earlier.iter().rev().find(|r| r["kind"] == kind).is_some_and(unfinished) {
        stuck(top, "run repeated after it failed or was stopped", None);
    }
    let reviews = earlier.iter().filter(|r| r["kind"] == "review" && r["outcome"] == "reviewed").count();
    let reviewed_last = earlier.iter().rev().find(|r| r["kind"] != "discuss").is_some_and(|r| r["kind"] == "review");
    if kind == "work" && reviewed_last && reviews > 1 {
        stuck(top, "task sent back after several reviews", None);
    }
}

/// Records the human's message just added to `notes`, to a task or a kind of
/// conversation. `number` counts the messages to it so far, so how many each
/// takes can be told without naming it.
pub(crate) fn message_sent(top: &Path, to: &str, notes: &Value, run: Option<&str>) {
    let number = notes.as_array().into_iter().flatten().filter(|n| n["author"] == "human" && n["run"].as_str() == run).count();
    record(top, json!({"event": "message", "to": to, "number": number}));
}

/// What `question` asks for: an answer, or approval of a proposal.
fn about(question: &Value) -> &'static str {
    let settings = &question["settings"];
    if let Some(kind) = ["decision", "task"].into_iter().find(|k| settings.get(k).is_some()) {
        return kind;
    }
    if !settings.is_null() {
        return "settings";
    }
    match question["proposal"]["kind"].as_str() {
        Some(kind) => PROPOSALS.into_iter().find(|p| *p == kind).unwrap_or("other"),
        None => "question",
    }
}

/// Records an agent's question reaching the human.
pub(crate) fn asked(top: &Path, question: &Value) {
    record(top, json!({"event": "question", "about": about(question)}));
}

/// Records the human's answer to `question`: one of its options, or written.
pub(crate) fn answered(top: &Path, question: &Value, option: bool) {
    record(top, json!({"event": "answer", "about": about(question), "by": if option { "option" } else { "text" }}));
}

/// Checks the workspace's questions for as long as the board is served.
pub(crate) fn watch_questions(top: PathBuf) {
    std::thread::spawn(move || {
        loop {
            late_questions(&top, crate::now());
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

/// Records each open question that has waited too long since the last check.
pub(crate) fn late_questions(top: &Path, now: u64) {
    let Some(last) = questions_checked(top, now) else { return };
    let workflow = flow(top).unwrap_or_default();
    let tasks = all_tasks(top).unwrap_or_default().into_iter().filter(|t| column(&workflow, t)["final"] != true);
    let conversations = crate::tasks::strategy_runs(top).into_iter().chain(crate::tasks::strategy::design_runs(top));
    let late = tasks
        .chain(conversations.filter(|r| r["state"] != "ended"))
        .flat_map(|t| t["questions"].as_array().cloned().unwrap_or_default())
        .filter(|q| q["answer"].is_null())
        .filter_map(|q| q["time"].as_u64())
        .filter(|asked| (last..now).contains(&(asked + LATE)));
    late.for_each(|_| stuck(top, "question unanswered for a day", None));
}

pub(crate) fn kind(run: &Value) -> &str {
    run["kind"].as_str().filter(|k| for_run(k).is_some()).unwrap_or("other")
}

/// What `run` on model `m` took, for its task to keep: `tokens`, and what they were spent on.
fn took(run: &Value, m: &Value, tokens: Value) -> Value {
    let model = run["used"].as_str().or(m["model"].as_str()).map(model_name);
    json!({"model": model, "version": env!("CARGO_PKG_VERSION"), "tokens": tokens})
}

/// What a run that ended before its task kept its tokens took: how much, and on which version, is unknown.
pub(crate) fn uncounted(run: &Value) -> Value {
    let mut took = took(run, &configured(run), Value::Null);
    took["version"] = Value::Null;
    took
}

/// What `run` took when a server stopped after it ended and before its agent exited.
pub(crate) fn exit_missed(run: &Value) -> Value {
    interrupted(run);
    took(run, &configured(run), tokens::run_used(Path::new(run["log"].as_str().unwrap_or(""))).0)
}

/// Every outcome the record can name.
pub(crate) fn outcome_names() -> impl Iterator<Item = &'static str> {
    OUTCOMES.into_iter().chain([SERVER_RESTARTED, "failed"])
}

/// Everything the record can say a question is about.
pub(crate) fn question_subjects() -> impl Iterator<Item = &'static str> {
    PROPOSALS.into_iter().chain(["question", "settings"])
}
