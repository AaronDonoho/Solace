//! Why each server stopped (D-266): a server logs its own stop when the app
//! asks it to or a migration restarts it, and a start logs the end of the one
//! before it when that one couldn't, with what the app knew about it, whether
//! the system restarted, and when that server last recorded it was alive.

use crate::error_log::{self, Entry, Severity};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Instant;
#[cfg(test)]
#[path = "stops_tests.rs"]
mod tests;
/// Why a migration's restart stopped a server.
pub(crate) const MIGRATION: &str = "Solace restarted it for a migration";

/// Why a server stopped when the app asked without saying why.
pub(crate) const ASKED: &str = "the app stopped it";

/// Why a server ended when nothing recorded it.
const UNEXPECTED: &str = "it ended unexpectedly";

const STOPPED: &str = "server stopped";

/// The longest text kept from the app, and the most lines of it.
const TEXT_LIMIT: usize = 500;

const LINES: usize = 20;

/// Logs this server's stop: why, how long it ran and the runs it leaves open.
pub(crate) fn log_stop(top: &Path, reason: &str, started: Instant) {
    let stop = json!({"reason": clip(reason), "ranSeconds": started.elapsed().as_secs(), "openRuns": open_runs(top)});
    log_stopped("board::stops.log_stop", None, stop);
}

/// Logs how the server that served `top` before start `own` ended, when it
/// couldn't log that itself, and returns why it ended when that is known.
/// `handoff` is what the app knew of a server; it counts only for the one it names.
pub(crate) fn previous_end(top: &Path, own: &str, handoff: &Value) -> Option<String> {
    let events = error_log::logged(Severity::Event);
    let starts: Vec<&Value> = events.iter().filter(|e| e["message"] == "server started").collect();
    let start = starts.iter().find(|e| e["server"] == own)?;
    let before = starts.iter().rev().find(|e| e["workspace"] == start["workspace"] && e["server"] != own)?;
    let previous = before["server"].as_str()?.to_string();
    if let Some(stopped) = events.iter().rev().find(|e| e["message"] == STOPPED && e["server"] == previous.as_str()) {
        return stopped["stop"]["reason"].as_str().map(String::from);
    }
    let named = handoff["server"] == previous.as_str();
    let handed = handoff["reason"].as_str().filter(|_| named).map(clip);
    let reason = handed.or_else(|| system_restarted(before, start).then(|| RESTARTED.to_string()));
    let mut stop = json!({"reason": reason.as_deref().unwrap_or(UNEXPECTED), "openRuns": open_runs(top)});
    if let Some(time) = last_alive(top, &previous) {
        stop["lastAlive"] = json!(time);
    }
    if named {
        stop["ranSeconds"] = handoff["ranSeconds"].clone();
        stop["output"] = json!(texts(&handoff["output"]));
    }
    log_stopped("board::stops.previous_end", Some(previous), stop);
    reason
}

/// Logs an error the desktop app met.
pub(crate) fn app_error(message: &str) {
    error_log::log(Severity::Error, Entry { function: "solace-app", message: clip(message), ..Entry::default() });
}

/// Logs the errors the app handed over as it started this server.
pub(crate) fn handed_errors(handoff: &Value) {
    texts(&handoff["errors"]).iter().for_each(|e| app_error(e));
}

/// What the app hands a start from `--handoff`: JSON in hex, which crosses
/// `wsl.exe`'s command line unchanged. Anything else is nothing.
pub(crate) fn handoff(hex: &str) -> Value {
    let bytes: Option<Vec<u8>> =
        (0..hex.len()).step_by(2).map(|i| hex.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect();
    bytes.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}

/// A restart note, with why the server stopped when that is known.
pub(crate) fn restart_note(text: &str, why: Option<&str>) -> String {
    match why {
        Some(why) => format!("{text} because {why}"),
        None => text.to_string(),
    }
}

fn log_stopped(function: &'static str, server: Option<String>, stop: Value) {
    error_log::log(Severity::Event, Entry { function, message: STOPPED.into(), server, stop: Some(stop), ..Entry::default() });
}

/// The runs open now: each task's and each workspace run's, by id and kind.
fn open_runs(top: &Path) -> Vec<Value> {
    let tasks = super::all_tasks(top).unwrap_or_default();
    let task_runs = tasks.iter().flat_map(|t| {
        let runs = t["runs"].as_array().into_iter().flatten().filter(|r| r["state"] != "ended");
        runs.map(move |r| json!({"task": t["id"], "run": r["id"], "kind": r["kind"]}))
    });
    task_runs.chain(crate::tasks::strategy::open_runs(top)).collect()
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).take(LINES).map(clip).collect()
}

pub(crate) fn clip(s: &str) -> String {
    s.chars().take(TEXT_LIMIT).collect()
}

/// Why a server ended when the system it ran on has started again since.
const RESTARTED: &str = "the computer or WSL restarted";

/// How often a running server records that it is alive.
const ALIVE_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether the system started again between two server starts; `false` when
/// either doesn't name its system start.
fn system_restarted(before: &Value, start: &Value) -> bool {
    let ids = (before["systemStart"].as_str(), start["systemStart"].as_str());
    matches!(ids, (Some(old), Some(new)) if old != new)
}

/// Where the server of `top` records that it is alive: a folder beside the
/// log's files, and a file name of the workspace's own.
fn alive_record(top: &Path) -> Option<(std::path::PathBuf, String)> {
    let name = crate::sha256(top.as_os_str().as_encoded_bytes());
    Some((error_log::folder()?.join("alive"), format!("{}.json", &name[..16])))
}

/// Records that `server`, which serves `top`, is alive now, in place of what
/// was recorded for `top` before. A failure is ignored, as the log's are.
pub(crate) fn record_alive(top: &Path, server: &str) {
    let Some((dir, name)) = alive_record(top) else { return };
    let record = json!({"server": server, "time": chrono::Utc::now().to_rfc3339()});
    let _ = crate::fsx::replace_bytes(&dir, &name, record.to_string().as_bytes());
}

/// When `server` last recorded that it was alive serving `top`, if it did.
pub(crate) fn last_alive(top: &Path, server: &str) -> Option<String> {
    let (dir, name) = alive_record(top)?;
    let record: Value = serde_json::from_slice(&std::fs::read(dir.join(name)).ok()?).ok()?;
    record["time"].as_str().filter(|_| record["server"] == server).map(String::from)
}

/// Records now, and from then on while this process runs, that `server` is alive.
pub(crate) fn keep_recording_alive(top: std::path::PathBuf, server: String) {
    record_alive(&top, &server);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(ALIVE_EVERY);
            record_alive(&top, &server);
        }
    });
}
