//! The error log's entries about agent runs (D-266): a run started, ended,
//! failed or was tried again. An entry names the kind of failure, never the
//! agent's words, which can quote the project or the human.

use crate::error_log::{self, Entry, Severity};
use serde_json::{Value, json};



/// Why a run failed. An agent's failure is named by its kind and exit code;
/// Solace's own failure carries its error, which is Solace's text.
pub(crate) enum RunFailure {
    Agent { kind: &'static str, exit: Option<i32> },
    Solace,
}

pub(crate) const TIMEOUT: &str = "timeout";

pub(crate) const ENDED_EARLY: &str = "ended without finishing";

pub(crate) const EXITED: &str = "exited without finishing";

pub(crate) const NO_SOLACE_CALL: &str = "no Solace call";

pub(crate) const SESSION_UNAVAILABLE: &str = "session unavailable";

pub(crate) const SERVER_RESTARTED: &str = "server restarted";

/// Logs run `run` of task `task` (none for a workspace run) starting.
pub(crate) fn started(task: Option<&str>, run: &Value) {
    event(task, run, "run started".into(), None, None);
}

/// Logs run `run` ending: how it ended and how long it took. A failed run's
/// outcome holds the agent's words, so it is logged as `failed`.
pub(crate) fn ended(task: Option<&str>, run: &Value) {
    let outcome = if run["failed"] == true { Some("failed".to_string()) } else { run["outcome"].as_str().map(String::from) };
    let seconds = run["ended"].as_u64().zip(run["started"].as_u64()).map(|(end, start)| end.saturating_sub(start));
    event(task, run, "run ended".into(), outcome, seconds);
}

/// Logs Solace trying run `run` again with a fresh agent, and why.
pub(crate) fn retried(task: Option<&str>, run: &Value, why: &str) {
    event(task, run, format!("automatic retry: {why}"), None, None);
}

/// Logs run `run` failing with `message`. The message is logged only when
/// it is Solace's own.
pub(crate) fn failed(task: Option<&str>, run: &Value, failure: &RunFailure, message: &str) {
    let entry = match failure {
        RunFailure::Agent { kind, exit } => Entry { message: format!("run failed: {kind}"), exit: *exit, ..Entry::default() },
        RunFailure::Solace => Entry {
            message: "run failed: Solace could not run it".into(),
            code: error_log::code(message),
            cause: Some(message.to_string()),
            ..Entry::default()
        },
    };
    let run = Some(error_log::run_facts(task, run));
    error_log::log(Severity::Error, Entry { function: "board::run_log.failed", run, ..entry });
}

/// Logs run `run` failing before its record could be read: only its id is known.
pub(crate) fn failed_unread(task: Option<&str>, rid: &str, failure: &RunFailure, message: &str) {
    failed(task, &json!({"id": rid}), failure, message);
}

fn event(task: Option<&str>, run: &Value, message: String, outcome: Option<String>, seconds: Option<u64>) {
    let run = Some(error_log::run_facts(task, run));
    error_log::log(Severity::Event, Entry { function: "board::run_log", message, run, outcome, seconds, ..Entry::default() });
}

/// Logs a human's message or answer reaching task `task` or run `run`,
/// without its text.
pub(crate) fn message_received(task: Option<&str>, run: Option<&str>, what: &str) {
    event(task, &json!({"id": run}), format!("{what} received"), None, None);
}

/// Logs a human pressing action `name` on task `task`, before it is refused or taken.
pub(crate) fn pressed(task: Option<&str>, name: &str) {
    event(task, &json!({}), format!("action pressed: {name}"), None, None);
}

/// Logs conversation `run` left waiting for the human after a server restart,
/// and whether its one retry was already used.
pub(crate) fn kept_open(run: &Value) {
    let used = if run["restart_retried"] == true { "already used" } else { "not used" };
    event(None, run, format!("conversation kept open: {SERVER_RESTARTED}, its one retry {used}"), None, None);
}

/// Logs a private copy of the human's Claude Code sign-in found in the folder
/// of run `rid`, and whether it is newer, without anything it holds.
pub(crate) fn private_sign_in(task: Option<&str>, rid: &str, newer: bool) {
    let age = if newer { "newer" } else { "not newer" };
    event(task, &json!({"id": rid}), format!("private Claude Code sign-in found, {age} than the human's"), None, None);
}
