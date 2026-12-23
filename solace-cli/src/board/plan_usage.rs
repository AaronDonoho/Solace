//! Plan usage: how much of its plan's limits each signed-in agent program has
//! used, in one format for every program. A limit is its `name`, the
//! `percent` used and when it `resets` (seconds since the epoch); either is
//! null when unknown. Readings come from the logs of runs as they are written,
//! or from asking the program itself, and are kept in `agent-usage.json`,
//! beside the system settings, so they are shared by every workspace and
//! outlast a restart.
use crate::board::agents::{KINDS, Kind, sign_in, signed_in};
use crate::board::codex::AppServer;
use crate::board::setup::config_path;
use crate::failure::Failure;
use crate::{fsx, jsonx, now};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
fn usage_path() -> PathBuf {
    config_path().with_file_name("agent-usage.json")
}

fn readings(path: &Path) -> Value {
    jsonx::read_opt(path).filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// Replaces the limits of `agent` that `limits` names; its others stay.
fn record(path: &Path, agent: &str, limits: Vec<Value>) -> Result<(), Failure> {
    update(path, agent, |mut kept| {
        for limit in limits {
            match kept.iter_mut().find(|k| k["name"] == limit["name"]) {
                Some(k) => *k = limit,
                None => kept.push(limit),
            }
        }
        kept
    })
}

/// `limit` as it stands at `now`: unknown once its reset has passed.
fn current(limit: &Value, now: u64) -> Option<Value> {
    let name = limit["name"].as_str()?;
    if limit["resets"].as_u64().is_some_and(|resets| resets <= now) {
        return Some(unknown(name));
    }
    Some(json!({"name": name, "percent": limit["percent"].as_f64(), "resets": limit["resets"].as_u64()}))
}

fn list(path: &Path, now: u64, signed_in: impl Fn(&Kind) -> bool) -> Value {
    let all = readings(path);
    KINDS
        .iter()
        .filter(|k| signed_in(k))
        .map(|k| {
            let limits: Vec<Value> = all[k.name].as_array().into_iter().flatten().filter_map(|l| current(l, now)).collect();
            json!({"agent": k.name, "label": k.label, "limits": limits})
        })
        .collect()
}

/// Every signed-in agent program with its plan's limits, as the pages read them.
pub(super) fn api() -> Value {
    let path = usage_path();
    ask_programs(&path, signed_in);
    list(&path, now(), signed_in)
}

/// Reads a run's log as its agent writes it, each line once, and records the
/// plan usage it reports.
pub(super) struct LogReader {
    kind: &'static Kind,
    log: fs::File,
    unread: Vec<u8>,
}

/// Claude Code's `rate_limit_event`: each limit under `unifiedWindows`, and
/// the one `rateLimitType` names, which older versions give alone and often
/// without its `utilization`.
pub(super) fn claude_usage(event: &Value) -> Vec<Value> {
    if event["type"] != "rate_limit_event" {
        return vec![];
    }
    let info = &event["rate_limit_info"];
    let windows = info["unifiedWindows"].as_object();
    let mut limits: Vec<Value> = windows.into_iter().flatten().map(|(id, window)| claude_window(id, window)).collect();
    if let Some(id) = info["rateLimitType"].as_str()
        && !windows.is_some_and(|w| w.contains_key(id))
    {
        limits.push(claude_window(id, info));
    }
    limits
}

/// One limit; its `utilization` is a fraction of 1, kept to a hundredth of a percent.
fn claude_window(id: &str, window: &Value) -> Value {
    let percent = window["utilization"].as_f64().filter(|u| *u >= 0.0).map(|u| (u * 10_000.0).round() / 100.0);
    json!({"name": claude_window_name(id), "percent": percent, "resets": window["resetsAt"].as_u64()})
}

/// `five_hour` is "5-hour", `seven_day_opus` is "7-day opus".
fn claude_window_name(id: &str) -> String {
    for (length, name) in [("five_hour", "5-hour"), ("seven_day", "7-day")] {
        if let Some(rest) = id.strip_prefix(length) {
            return format!("{name}{}", rest.replace('_', " "));
        }
    }
    id.replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;
    use std::io::Write;

    const RESET: u64 = 1_790_578_200;

    const WEEK_RESET: u64 = 1_791_036_000;

    fn with_percentages(five_hour: f64, seven_day: f64) -> Value {
        json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"allowed","resetsAt":RESET,"rateLimitType":"five_hour",
            "unifiedWindows":{
                "five_hour":{"utilization":five_hour,"resetsAt":RESET},
                "seven_day":{"utilization":seven_day,"resetsAt":WEEK_RESET},
            },
        }})
    }

    fn status_only() -> Value {
        json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":RESET,"rateLimitType":"five_hour"}})
    }

    fn limit(name: &str, percent: Option<f64>, resets: Option<u64>) -> Value {
        json!({"name":name,"percent":percent,"resets":resets})
    }

    fn claude() -> Value {
        json!({"agent":"claude","model":"m"})
    }

    /// Claude Code's limits in the list at `now`, with only it signed in.
    fn claude_limits(path: &Path, now: u64) -> Value {
        let all = list(path, now, |k| k.name == "claude");
        assert_eq!(all.as_array().unwrap().len(), 1);
        assert_eq!((&all[0]["agent"], &all[0]["label"]), (&json!("claude"), &json!("Claude Code")));
        all[0]["limits"].clone()
    }

    fn append(log: &Path, text: &str) {
        fs::OpenOptions::new().create(true).append(true).open(log).unwrap().write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn an_event_gives_each_limit_with_its_percentage_and_reset() {
        assert_eq!(
            claude_usage(&with_percentages(0.09, 0.07)),
            [limit("5-hour", Some(9.0), Some(RESET)), limit("7-day", Some(7.0), Some(WEEK_RESET))]
        );
        assert!(claude_usage(&json!({"type":"assistant","rate_limit_info":{"rateLimitType":"five_hour"}})).is_empty());
    }

    #[test]
    fn a_missing_percentage_is_unknown_and_an_unfamiliar_limit_is_kept() {
        assert_eq!(claude_usage(&status_only()), [limit("5-hour", None, Some(RESET))]);
        let warning = json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"allowed_warning","resetsAt":WEEK_RESET,"rateLimitType":"seven_day_opus","utilization":0.85,
        }});
        assert_eq!(claude_usage(&warning), [limit("7-day opus", Some(85.0), Some(WEEK_RESET))]);
        let unfamiliar = json!({"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"one_month":{}}}});
        assert_eq!(claude_usage(&unfamiliar), [limit("one month", None, None)]);
    }

    #[test]
    fn a_newer_event_replaces_only_the_limits_it_names() {
        let dir = Scratch::new();
        let path = dir.join("agent-usage.json");
        record(&path, "claude", claude_usage(&with_percentages(0.5, 0.2))).unwrap();
        record(&path, "claude", claude_usage(&status_only())).unwrap();
        assert_eq!(
            claude_limits(&path, RESET - 1),
            json!([limit("5-hour", None, Some(RESET)), limit("7-day", Some(20.0), Some(WEEK_RESET))])
        );
    }

    #[test]
    fn a_limit_is_unknown_once_its_reset_has_passed() {
        let dir = Scratch::new();
        let path = dir.join("agent-usage.json");
        record(&path, "claude", claude_usage(&with_percentages(0.5, 0.2))).unwrap();
        assert_eq!(claude_limits(&path, RESET - 1)[0], limit("5-hour", Some(50.0), Some(RESET)));
        assert_eq!(claude_limits(&path, RESET), json!([limit("5-hour", None, None), limit("7-day", Some(20.0), Some(WEEK_RESET))]));
    }

    #[test]
    fn only_signed_in_programs_are_listed() {
        let dir = Scratch::new();
        let path = dir.join("agent-usage.json");
        record(&path, "claude", claude_usage(&with_percentages(0.5, 0.2))).unwrap();
        assert_eq!(list(&path, 0, |_| false), json!([]));
        assert_eq!(list(&path, 0, |k| k.name == "codex"), json!([{"agent":"codex","label":"Codex","limits":[]}]));
    }

    #[test]
    fn a_damaged_file_gives_no_limits_and_is_replaced() {
        let dir = Scratch::new();
        let path = dir.join("agent-usage.json");
        for damaged in ["{\"claude\":", "[]", "{\"claude\":7}", "{\"claude\":[7]}"] {
            fs::write(&path, damaged).unwrap();
            assert_eq!(claude_limits(&path, 0), json!([]), "{damaged}");
            record(&path, "claude", claude_usage(&status_only())).unwrap();
            assert_eq!(claude_limits(&path, 0), json!([limit("5-hour", None, Some(RESET))]), "{damaged}");
        }
    }

    #[test]
    fn a_log_is_read_as_it_is_written_and_each_line_once() {
        let dir = Scratch::new();
        let (path, older, newer) = (dir.join("agent-usage.json"), dir.join("older.log"), dir.join("newer.log"));
        let event = with_percentages(0.1, 0.1).to_string();
        let (start, rest) = event.split_at(40);
        append(&older, &format!("plain words\n{{\"type\":\"assistant\"{event}\n{start}"));
        let mut first = LogReader::new(&claude(), &older).unwrap();
        first.record_new(&path).unwrap();
        assert!(!path.exists());
        append(&older, &format!("{rest}\n"));
        first.record_new(&path).unwrap();
        assert_eq!(claude_limits(&path, 0)[0]["percent"], 10.0);
        append(&newer, &format!("{}\n", with_percentages(0.3, 0.1)));
        LogReader::new(&claude(), &newer).unwrap().record_new(&path).unwrap();
        append(&older, "{\"type\":\"result\"}\n");
        first.record_new(&path).unwrap();
        assert_eq!(claude_limits(&path, 0)[0]["percent"], 30.0);
    }

    #[test]
    fn runs_on_an_endpoint_or_their_own_program_are_not_read() {
        let dir = Scratch::new();
        let log = dir.join("run.log");
        append(&log, "");
        assert!(LogReader::new(&json!({"agent":"claude","model":"m","endpoint":{"base_url":"http://localhost:1"}}), &log).is_none());
        assert!(LogReader::new(&json!({"agent":"claude","run":["claude"]}), &log).is_none());
        assert!(LogReader::new(&claude(), &log).is_some());
    }

    fn codex_window(used: f64, minutes: u64, resets: u64) -> Value {
        json!({"usedPercent":used,"windowDurationMins":minutes,"resetsAt":resets})
    }

    /// A stand-in for Codex that gives `answer` to the request after `initialize`.
    fn codex_saying(answer: &str) -> Option<AppServer> {
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", "read a; echo '{\"id\":1,\"result\":{}}'; read b; read c; printf '%s\\n' \"$0\"; read d", answer]);
        AppServer::start(sh, Duration::from_secs(10))
    }

    #[test]
    fn codex_gives_each_limit_named_by_its_length() {
        let answer = json!({"id":2,"result":{"rateLimits":{
            "primary":codex_window(25.0, 300, RESET),"secondary":codex_window(60.0, 10080, WEEK_RESET),
        }}});
        assert_eq!(
            codex_answer(codex_saying(&answer.to_string()).unwrap()),
            Some(vec![limit("5-hour", Some(25.0), Some(RESET)), limit("7-day", Some(60.0), Some(WEEK_RESET))])
        );
        assert_eq!([15, 60, 43200].map(length_name), ["15-minute", "1-hour", "30-day"]);
    }

    #[test]
    fn a_codex_window_keeps_what_it_gives() {
        let answer = json!({"rateLimits":{"primary":{"windowDurationMins":300,"resetsAt":RESET},"secondary":{"usedPercent":7}}});
        assert_eq!(codex_limits(&answer), Some(vec![limit("5-hour", None, Some(RESET)), limit("secondary", Some(7.0), None)]));
        assert_eq!(codex_limits(&json!({"rateLimits":{"primary":null,"secondary":null}})), Some(vec![]));
    }

    #[test]
    fn codex_lists_its_other_limits_and_the_plans_own_once() {
        let plan = json!({"limitId":"codex","primary":codex_window(25.0, 300, RESET),"secondary":null});
        let answer = json!({"rateLimits":plan,"rateLimitsByLimitId":{
            "codex_other":{"limitId":"codex_other","limitName":"Spark","primary":codex_window(90.0, 300, RESET)},
            "codex":plan,
            "codex_more":{"primary":codex_window(5.0, 300, RESET)},
        }});
        assert_eq!(
            codex_limits(&answer),
            Some(vec![
                limit("5-hour", Some(25.0), Some(RESET)),
                limit("codex_more 5-hour", Some(5.0), Some(RESET)),
                limit("Spark 5-hour", Some(90.0), Some(RESET)),
            ])
        );
    }

    #[test]
    fn no_answer_an_error_or_an_unreadable_one_is_none() {
        let mut silent = std::process::Command::new("sleep");
        silent.arg("30");
        let started = Instant::now();
        assert!(AppServer::start(silent, Duration::from_millis(100)).is_none());
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(AppServer::start(std::process::Command::new("solace-no-such-codex"), Duration::from_secs(10)).is_none());
        for said in ["{\"id\":2,\"error\":{\"code\":-32600}}", "{\"id\":2,\"result\":\"soon\"}", "{\"id\":2,\"result\":{\"rateLimits\":7}}"]
        {
            assert_eq!(codex_answer(codex_saying(said).unwrap()), None, "{said}");
        }
    }

    #[test]
    fn an_answer_replaces_every_limit_and_none_makes_them_unknown() {
        let dir = Scratch::new();
        let path = dir.join("agent-usage.json");
        let codex = || list(&path, 0, |k| k.name == "codex")[0]["limits"].clone();
        record(&path, "claude", claude_usage(&with_percentages(0.5, 0.2))).unwrap();
        let claude_before = claude_limits(&path, 0);
        record_answer(&path, "codex", None).unwrap();
        assert_eq!(codex(), json!([]));
        let (short, week) = (limit("5-hour", Some(25.0), Some(RESET)), limit("7-day", Some(60.0), Some(WEEK_RESET)));
        record_answer(&path, "codex", Some(vec![short.clone(), week])).unwrap();
        record_answer(&path, "codex", Some(vec![short.clone()])).unwrap();
        assert_eq!(codex(), json!([short]));
        record_answer(&path, "codex", None).unwrap();
        assert_eq!(codex(), json!([limit("5-hour", None, None)]));
        assert_eq!(claude_limits(&path, 0), claude_before);
    }

    #[test]
    fn a_program_is_asked_once_a_minute() {
        let (mut asked, start) = (BTreeMap::new(), Instant::now());
        let mut at = |seconds| due(&mut asked, "codex", start + Duration::from_secs(seconds));
        assert_eq!([at(0), at(1), at(59), at(60), at(61)], [true, false, false, true, false]);
    }
}

impl LogReader {
    /// None for a model on its own endpoint or program, which has no plan.
    pub(super) fn new(m: &Value, log: &Path) -> Option<LogReader> {
        Some(LogReader { kind: sign_in(m)?, log: fs::File::open(log).ok()?, unread: vec![] })
    }

    /// Records what the log gained since the last read. A failure is logged
    /// and never reaches the run.
    pub(super) fn read(&mut self) {
        if let Err(e) = self.record_new(&usage_path()) {
            crate::error_log::error("board::plan_usage.LogReader::read", "solace: could not record the agent's plan usage", Some(&e.0));
        }
    }

    fn record_new(&mut self, path: &Path) -> Result<(), Failure> {
        if self.log.read_to_end(&mut self.unread)? == 0 {
            return Ok(());
        }
        // A line still being written waits for its end.
        let Some(end) = self.unread.iter().rposition(|b| *b == b'\n') else { return Ok(()) };
        let lines: Vec<u8> = self.unread.drain(..=end).collect();
        let events = lines.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice::<Value>(line).ok());
        for limits in events.map(|e| (self.kind.usage)(&e)).filter(|limits| !limits.is_empty()) {
            record(path, self.kind.name, limits)?;
        }
        Ok(())
    }
}

/// Saves what `change` makes of the limits kept for `agent`.
fn update(path: &Path, agent: &str, change: impl FnOnce(Vec<Value>) -> Vec<Value>) -> Result<(), Failure> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Each workspace's server writes this file.
    let _writer = fsx::lock_file(&path.with_extension("lock"))?;
    let mut all = readings(path);
    let kept = all[agent].as_array().cloned().unwrap_or_default();
    all[agent] = json!(change(kept));
    jsonx::write_pretty(path, &all)
}

/// Replaces every limit of `agent` with its `answer`; with none, the limits
/// already known become unknown.
fn record_answer(path: &Path, agent: &str, answer: Option<Vec<Value>>) -> Result<(), Failure> {
    update(path, agent, |kept| answer.unwrap_or_else(|| kept.iter().filter_map(|l| l["name"].as_str()).map(unknown).collect()))
}

fn unknown(name: &str) -> Value {
    json!({"name": name, "percent": null, "resets": null})
}

/// How long a program's answer, or its silence, stands before it is asked again.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// How long a program may take to answer; under `ASK_AGAIN`, so it is never
/// asked twice at once.
const ANSWER_DEADLINE: Duration = Duration::from_secs(20);

/// When each program was last asked for its limits.
static ASKED: Mutex<BTreeMap<&'static str, Instant>> = Mutex::new(BTreeMap::new());

/// Asks each signed-in program that can say its limits and is due, in the
/// background; the caller lists the last readings.
fn ask_programs(path: &Path, signed_in: impl Fn(&Kind) -> bool) {
    for k in KINDS {
        let Some(ask) = k.ask_usage else { continue };
        if !signed_in(k) || !due(&mut ASKED.lock().unwrap(), k.name, Instant::now()) {
            continue;
        }
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            if let Err(e) = record_answer(&path, k.name, ask()) {
                let message = format!("solace: could not record {}'s plan usage", k.label);
                crate::error_log::error("board::plan_usage.ask_programs", &message, Some(&e.0));
            }
        });
    }
}

/// Whether to ask `agent` at `now`; a yes counts as asking it.
fn due(asked: &mut BTreeMap<&'static str, Instant>, agent: &'static str, now: Instant) -> bool {
    if asked.get(agent).is_some_and(|at| now.duration_since(*at) < ASK_AGAIN) {
        return false;
    }
    asked.insert(agent, now);
    true
}

/// Codex's limits, asked of the program itself.
pub(super) fn codex_usage() -> Option<Vec<Value>> {
    codex_answer(AppServer::open(ANSWER_DEADLINE)?)
}

fn codex_answer(mut server: AppServer) -> Option<Vec<Value>> {
    codex_limits(&server.ask("account/rateLimits/read", None)?)
}

/// The limits in Codex's answer: the plan's own in `rateLimits`, then any
/// others in `rateLimitsByLimitId`, which repeats the plan's own.
fn codex_limits(answer: &Value) -> Option<Vec<Value>> {
    let plan = answer.get("rateLimits").filter(|p| p.is_object())?;
    let plan_id = plan["limitId"].as_str().unwrap_or("codex");
    let by_id = answer["rateLimitsByLimitId"].as_object();
    let mut others: Vec<(&String, &Value)> = by_id.into_iter().flatten().filter(|(id, _)| *id != plan_id).collect();
    others.sort_by_key(|(id, _)| *id);
    let mut limits = codex_windows("", plan);
    for (id, other) in others {
        limits.extend(codex_windows(&format!("{} ", other["limitName"].as_str().unwrap_or(id)), other));
    }
    Some(limits)
}

fn codex_windows(prefix: &str, limit: &Value) -> Vec<Value> {
    ["primary", "secondary"]
        .into_iter()
        .filter(|id| !limit[*id].is_null())
        .map(|id| {
            let window = &limit[id];
            let name = window["windowDurationMins"].as_u64().filter(|m| *m > 0).map_or(id.to_string(), length_name);
            let percent = window["usedPercent"].as_f64().filter(|p| *p >= 0.0);
            json!({"name": format!("{prefix}{name}"), "percent": percent, "resets": window["resetsAt"].as_u64()})
        })
        .collect()
}

/// 300 minutes is "5-hour", 10080 is "7-day".
fn length_name(minutes: u64) -> String {
    match minutes {
        m if m % 1440 == 0 => format!("{}-day", m / 1440),
        m if m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-minute"),
    }
}
