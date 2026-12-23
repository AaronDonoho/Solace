//! The tokens an agent reports in its run's log, whichever program wrote it,
//! and what a whole run used: one run can start several agents in turn, each
//! overwriting the log of the one before, so what each used is kept beside the
//! log until the run ends.

use crate::board::runs::context_tokens;
use crate::jsonx;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Token counts, each none when the agent didn't report it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Tokens {
    /// All input sent, the cached part included.
    pub(crate) input: Option<u64>,
    pub(crate) cache_read: Option<u64>,
    pub(crate) cache_write: Option<u64>,
    pub(crate) output: Option<u64>,
}

impl Tokens {
    const ZERO: Tokens = Tokens { input: Some(0), cache_read: Some(0), cache_write: Some(0), output: Some(0) };

    fn each(self, other: Tokens, f: impl Fn(Option<u64>, Option<u64>) -> Option<u64>) -> Tokens {
        Tokens {
            input: f(self.input, other.input),
            cache_read: f(self.cache_read, other.cache_read),
            cache_write: f(self.cache_write, other.cache_write),
            output: f(self.output, other.output),
        }
    }

    fn and(self, other: Tokens) -> Tokens {
        self.each(other, |a, b| a.zip(b).map(|(a, b)| a + b).or(a).or(b))
    }

    /// What was used since `before`, an earlier total; none when this total is lower.
    fn since(self, before: Tokens) -> Option<Tokens> {
        let lower = |now: Option<u64>, then: Option<u64>| now.zip(then).is_some_and(|(now, then)| now < then);
        if lower(self.input, before.input) || lower(self.output, before.output) {
            return None;
        }
        Some(self.each(before, |now, then| now?.checked_sub(then?)))
    }

    fn any(self) -> bool {
        self.input.unwrap_or(0) + self.output.unwrap_or(0) > 0
    }

    /// The input the cache had no part in.
    fn uncached(self) -> Option<u64> {
        self.input?.checked_sub(self.cache_read.unwrap_or(0) + self.cache_write.unwrap_or(0))
    }

    fn to_json(self) -> Value {
        json!({"input": self.input, "cacheRead": self.cache_read, "cacheWrite": self.cache_write, "output": self.output})
    }

    fn from_json(v: &Value) -> Tokens {
        let n = |key: &str| v[key].as_u64();
        Tokens { input: n("input"), cache_read: n("cacheRead"), cache_write: n("cacheWrite"), output: n("output") }
    }
}

/// Codex's `usage`: its input counts the cached part too.
pub(crate) fn codex(usage: &Value) -> Tokens {
    let n = |key: &str| usage[key].as_u64();
    Tokens {
        input: n("input_tokens"),
        cache_read: n("cached_input_tokens"),
        cache_write: n("cache_write_input_tokens"),
        output: n("output_tokens"),
    }
}

/// Claude Code's `usage`, from Anthropic or an endpoint of its own.
pub(crate) fn claude(usage: &Value) -> Tokens {
    Tokens {
        input: Some(context_tokens(usage)),
        cache_read: usage["cache_read_input_tokens"].as_u64(),
        cache_write: usage.get("cache_creation_input_tokens").map(|n| n.as_u64().unwrap_or(0)),
        output: usage["output_tokens"].as_u64(),
    }
}

/// How much of what was used the agent reported.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reported {
    Complete,
    Partial,
    Unknown,
}

impl Reported {
    fn name(self) -> &'static str {
        match self {
            Reported::Complete => "complete",
            Reported::Partial => "partial",
            Reported::Unknown => "unknown",
        }
    }

    fn named(name: Option<&str>) -> Reported {
        [Reported::Complete, Reported::Partial].into_iter().find(|r| Some(r.name()) == name).unwrap_or(Reported::Unknown)
    }
}

/// What one agent, or a whole run, used.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Used {
    tokens: Tokens,
    /// The input of the first model call.
    first_call: Option<u64>,
    reported: Reported,
}

impl Used {
    const UNKNOWN: Used = Used {
        tokens: Tokens { input: None, cache_read: None, cache_write: None, output: None },
        first_call: None,
        reported: Reported::Unknown,
    };

    fn and(self, next: Used) -> Used {
        Used {
            tokens: self.tokens.and(next.tokens),
            first_call: self.first_call.or(next.first_call),
            reported: if self.reported == next.reported { self.reported } else { Reported::Partial },
        }
    }

    fn to_json(self) -> Value {
        let mut v = self.tokens.to_json();
        v["firstCall"] = json!(self.first_call);
        v["reported"] = json!(self.reported.name());
        v
    }

    fn from_json(v: &Value) -> Used {
        Used { tokens: Tokens::from_json(v), first_call: v["firstCall"].as_u64(), reported: Reported::named(v["reported"].as_str()) }
    }

    /// The usage record's form: `input` is only what the cache had no part in.
    fn entry(self) -> Value {
        let mut v = self.to_json();
        v["input"] = json!(self.tokens.uncached());
        v
    }
}

/// What the agent that wrote `log` reported. Claude Code gives a total for each
/// turn; the calls after the last one give only their input, since the output
/// they name is a placeholder. A total of nothing is a crash's, not a count.
fn reported(log: &Path) -> Used {
    let text = fs::read(log).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
    let mut total: Option<Tokens> = None;
    let mut first_call = None;
    let mut calls: HashMap<String, Tokens> = HashMap::new();
    for e in text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        match e["type"].as_str().unwrap_or("") {
            "turn.completed" => total = Some(codex(&e["usage"])).filter(|t| t.any()).or(total),
            "assistant" if e["parent_tool_use_id"].is_null() => {
                let call = Tokens { output: None, ..claude(&e["message"]["usage"]) };
                if call.any() {
                    first_call = first_call.or(call.input);
                    calls.insert(e["message"]["id"].to_string(), call);
                }
            }
            "result" => {
                let turn = claude(&e["usage"]);
                if turn.any() {
                    total = Some(total.map_or(turn, |t| t.and(turn)));
                    calls.clear();
                }
            }
            _ => {}
        }
    }
    let reported = match (total, calls.is_empty()) {
        (_, false) => Reported::Partial,
        (Some(_), true) => Reported::Complete,
        (None, true) => Reported::Unknown,
    };
    let tokens = calls.into_values().chain(total).reduce(Tokens::and).unwrap_or_default();
    Used { tokens, first_call, reported }
}

/// What a Codex agent itself used: it reports its whole conversation's total,
/// so what the conversation in `folder` had used before is taken off. A turn
/// that failed reports nothing, and its tokens show in the next total.
fn own(conversation: Used, folder: &Path, resumed: bool) -> Used {
    let path = folder.join("conversation-tokens.json");
    let before = if resumed { jsonx::read_opt(&path) } else { Some(json!({"total": Tokens::ZERO.to_json(), "exact": true})) };
    let known = conversation.reported == Reported::Complete;
    let total = if known { Some(conversation.tokens.to_json()) } else { before.as_ref().map(|b| b["total"].clone()) };
    if let Some(total) = total
        && jsonx::write_pretty(&path, &json!({"total": total, "exact": known})).is_err()
    {
        // An old total would count this agent's tokens again.
        let _ = fs::remove_file(&path);
    }
    let used = before.filter(|_| known).and_then(|before| {
        let tokens = conversation.tokens.since(Tokens::from_json(&before["total"]))?;
        let reported = if before["exact"] == true { Reported::Complete } else { Reported::Partial };
        Some(Used { tokens, reported, ..conversation })
    });
    used.unwrap_or(Used::UNKNOWN)
}

/// Where a run's tokens so far are kept, beside its log.
fn kept(log: &Path) -> PathBuf {
    log.with_extension("tokens")
}

fn log_length(log: &Path) -> u64 {
    fs::metadata(log).map_or(0, |m| m.len())
}

/// Adds what the agent that wrote `log` used to its run's tokens. `folder`
/// holds its conversation, and `resumed` says whether it continued one.
pub(crate) fn agent_ended(log: &Path, agent: &str, folder: Option<&Path>, resumed: bool) {
    let used = match folder {
        _ if agent != "codex" => reported(log),
        Some(folder) => own(reported(log), folder, resumed),
        None if resumed => Used::UNKNOWN,
        None => reported(log),
    };
    let before = jsonx::read_opt(&kept(log));
    let (used, resumed) = before.map_or((used, resumed), |v| (Used::from_json(&v).and(used), v["resumed"] == true));
    let mut v = used.to_json();
    v["resumed"] = json!(resumed);
    v["counted"] = json!(log_length(log));
    let _ = jsonx::write_pretty(&kept(log), &v);
}

/// Adds what an agent that a server restart cut off had used, unless its log
/// was counted before the restart.
pub(crate) fn agent_interrupted(log: &Path, agent: &str, resumed: bool) {
    let length = log_length(log);
    if length > 0 && jsonx::read_opt(&kept(log)).is_none_or(|v| v["counted"] != length) {
        agent_ended(log, agent, None, resumed);
    }
}

/// What the run with `log` used, for the usage record, and whether it resumed
/// a conversation. The run has ended: nothing is kept beside its log any more.
pub(crate) fn run_used(log: &Path) -> (Value, bool) {
    let Some(v) = jsonx::read_opt(&kept(log)) else { return (Used::UNKNOWN.entry(), false) };
    let _ = fs::remove_file(kept(log));
    (Used::from_json(&v).entry(), v["resumed"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;

    fn write(log: &Path, events: &[Value]) {
        fs::write(log, events.iter().map(|e| format!("{e}\n")).collect::<String>()).unwrap();
    }

    fn turn(input: u64, cached: u64, output: u64) -> Value {
        json!({"type":"turn.completed","usage":{"input_tokens":input,"cached_input_tokens":cached,"output_tokens":output}})
    }

    fn call(id: &str, input: u64) -> Value {
        json!({"type":"assistant","message":{"id":id,"content":[],"usage":{
            "input_tokens":input,"cache_read_input_tokens":100,"cache_creation_input_tokens":10,"output_tokens":1}}})
    }

    fn result(input: u64, output: u64) -> Value {
        json!({"type":"result","usage":{
            "input_tokens":input,"cache_read_input_tokens":100,"cache_creation_input_tokens":10,"output_tokens":output}})
    }

    /// The four counts, the first call and how much was reported.
    fn counts(v: &Value) -> Value {
        json!([v["input"], v["cacheRead"], v["cacheWrite"], v["output"], v["firstCall"], v["reported"]])
    }

    #[test]
    fn a_resumed_codex_run_counts_only_its_own_tokens() {
        let dir = Scratch::new();
        let log = dir.join("run.jsonl");
        let run = |events: &[Value], resumed: bool| {
            write(&log, events);
            agent_ended(&log, "codex", Some(&dir), resumed);
            counts(&run_used(&log).0)
        };
        let unknown = json!([null, null, null, null, null, "unknown"]);
        assert_eq!(run(&[turn(100, 40, 10)], false), json!([60, 40, null, 10, null, "complete"]));
        assert_eq!(run(&[turn(250, 140, 25)], true), json!([50, 100, null, 15, null, "complete"]));
        // A failed turn reports nothing; the next total holds its tokens too.
        assert_eq!(run(&[json!({"type":"turn.failed"})], true), unknown);
        assert_eq!(run(&[turn(400, 140, 30)], true), json!([150, 0, null, 5, null, "partial"]));
        assert_eq!(run(&[turn(10, 0, 1)], true), unknown);
        fs::remove_file(dir.join("conversation-tokens.json")).unwrap();
        assert_eq!(run(&[turn(900, 0, 90)], true), unknown);
    }

    #[test]
    fn every_claude_code_turn_and_agent_of_a_run_is_counted() {
        let dir = Scratch::new();
        let log = dir.join("run.jsonl");
        write(&log, &[call("m1", 5), call("m1", 5), result(5, 7), call("m2", 6), result(6, 8)]);
        agent_ended(&log, "claude", None, false);
        write(&log, &[call("m3", 1), result(1, 2)]);
        agent_ended(&log, "claude", None, false);
        assert_eq!(counts(&run_used(&log).0), json!([12, 300, 30, 17, 115, "complete"]));
    }

    #[test]
    fn a_stopped_claude_code_run_has_its_input_and_no_output() {
        let dir = Scratch::new();
        let log = dir.join("run.jsonl");
        write(&log, &[call("m1", 5), call("m1", 5), call("m2", 6)]);
        agent_ended(&log, "claude", None, false);
        assert_eq!(counts(&run_used(&log).0), json!([11, 200, 20, null, 115, "partial"]));
    }

    #[test]
    fn no_report_or_an_empty_one_is_unknown() {
        let dir = Scratch::new();
        let log = dir.join("run.jsonl");
        let unknown = json!([null, null, null, null, null, "unknown"]);
        assert_eq!(counts(&run_used(&log).0), unknown);
        let crashed = json!({"type":"result","is_error":true,"usage":{"input_tokens":0,"output_tokens":0}});
        for event in [json!("plain words"), crashed] {
            write(&log, &[event]);
            agent_ended(&log, "claude", None, false);
            assert_eq!(counts(&run_used(&log).0), unknown);
        }
    }

    #[test]
    fn an_endpoint_that_counts_the_cache_as_input_has_it_taken_off_once() {
        let dir = Scratch::new();
        let log = dir.join("run.jsonl");
        write(&log, &[json!({"type":"result","usage":{"input_tokens":310,"cache_read_input_tokens":300,"output_tokens":9}})]);
        agent_ended(&log, "claude", None, false);
        assert_eq!(counts(&run_used(&log).0), json!([10, 300, null, 9, null, "complete"]));
    }

    #[test]
    fn an_agent_cut_off_by_a_restart_is_counted_once() {
        let dir = Scratch::new();
        let log = dir.join("run.jsonl");
        write(&log, &[call("m1", 5)]);
        agent_interrupted(&log, "claude", false);
        agent_interrupted(&log, "claude", false);
        assert_eq!(counts(&run_used(&log).0), json!([5, 100, 10, null, 115, "partial"]));
    }
}

/// The sum of `entries`, each in the usage record's form; complete only if every one is.
pub(crate) fn sum<'a>(entries: impl Iterator<Item = &'a Value>) -> Value {
    let nothing = Used { tokens: Tokens::ZERO, first_call: None, reported: Reported::Complete };
    let mut v = entries.map(Used::from_json).reduce(Used::and).unwrap_or(nothing).to_json();
    v.as_object_mut().unwrap().remove("firstCall");
    v
}
