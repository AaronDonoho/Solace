use super::*;
use crate::error_log::with_log;
use crate::testing::Scratch;
use std::fs;

/// The reply to `ask` when the record holds `lines`.
fn with_record<T>(lines: &[String], ask: impl FnOnce() -> T) -> T {
    let dir = Scratch::new();
    let log = dir.join("log");
    fs::create_dir_all(log.join("usage")).unwrap();
    fs::write(log.join("usage/2026-12.jsonl"), lines.join("\n") + "\n").unwrap();
    with_log(&log, ask)
}

fn line(day: &str, version: &str, mut entry: Value) -> String {
    entry["day"] = json!(day);
    entry["version"] = json!(version);
    if entry["workspace"].is_null() {
        entry["workspace"] = json!("w1");
    }
    entry.to_string()
}

fn page(name: &str) -> Value {
    json!({"event": "page", "page": name})
}

fn tokens(input: u64, read: u64, write: u64, output: u64) -> Value {
    json!({"input": input, "cacheRead": read, "cacheWrite": write, "output": output, "reported": "complete"})
}

fn run(model: &str, effort: &str, tokens: Value) -> Value {
    json!({"event": "run", "kind": "work", "model": model, "effort": effort, "outcome": "finished", "tokens": tokens})
}

fn december(since: Option<&str>) -> Choice {
    Choice { first: "2026-11-23".into(), last: "2026-12-22".into(), since: since.map(String::from) }
}

fn text_of(reply: Value) -> String {
    reply["text"].as_str().unwrap_or_else(|| panic!("no text in {reply}")).to_string()
}

#[test]
fn a_known_record_gives_the_whole_summary() {
    let day = "2026-12-20";
    let opus = "claude-opus-5-6";
    let mut repeated = run(opus, "high", tokens(200_000, 1_700_000, 0, 26_000));
    repeated["repeated"] = json!(true);
    repeated["resumed"] = json!(true);
    let mut failed = run(opus, "high", tokens(500_000, 1_500_000, 400_000, 25_000));
    failed["outcome"] = json!("failed");
    let mut stopped = run("gpt-5.6", "low", json!({"input": 10, "reported": "partial"}));
    stopped["kind"] = json!("review");
    stopped["outcome"] = json!("stopped");
    let group = |kind: &str, model: &str, version: &str, count: u64| json!({"kind": kind, "model": model, "effort": "high", "version": version, "count": count});
    let task =
        |runs: Value, tokens: Value| json!({"event": "task", "runs": runs, "tokens": tokens, "lines": {"added": 150, "removed": 30}});
    let mut second = page("board");
    second["workspace"] = json!("w2");
    let now = [
        page("board"),
        second,
        page("system review"),
        json!({"event": "action", "action": "start build"}),
        json!({"event": "action", "action": "task: start_over"}),
        json!({"event": "action", "action": "task: start_over"}),
        json!({"event": "refused", "action": "save design", "code": "E7001"}),
        json!({"event": "stuck", "sign": "action refused repeatedly", "action": "save design"}),
        json!({"event": "stuck", "sign": "question unanswered for a day"}),
        json!({"event": "message", "to": "task", "number": 1}),
        json!({"event": "message", "to": "task", "number": 1}),
        json!({"event": "message", "to": "task", "number": 2}),
        json!({"event": "message", "to": "task", "number": 3}),
        json!({"event": "question", "about": "question"}),
        json!({"event": "question", "about": "decision"}),
        json!({"event": "answer", "about": "question", "by": "option"}),
        json!({"event": "answer", "about": "decision", "by": "text"}),
        run(opus, "high", tokens(100_000, 1_800_000, 0, 24_000)),
        repeated,
        stopped,
        task(
            json!([group("work", opus, "0.2.12", 2), group("review", "gpt-5.6", "0.2.12", 1)]),
            tokens(1_000_000, 5_000_000, 200_000, 85_000),
        ),
        task(json!([group("work", opus, "0.2.11", 1), group("work", opus, "0.2.12", 1)]), tokens(400, 500, 0, 950)),
        task(json!([]), tokens(0, 0, 0, 0)),
    ];
    let mut lines: Vec<String> = now.into_iter().map(|entry| line(day, "0.2.12", entry)).collect();
    lines.push(line("2026-12-01", "0.2.11", failed));
    let shown = with_record(&lines, || reply(&december(None), "Linux (WSL)")).unwrap();
    assert_eq!((&shown["notice"], &shown["versions"]), (&Value::Null, &json!(["0.2.12", "0.2.11"])));
    let used = ["start build", "task: start_over", "save design"];
    let unused: Vec<String> =
        action_names().iter().filter(|name| !used.contains(&name.as_str())).map(|name| name.replace('_', " ")).collect();
    let expected = format!(
        r#"Solace usage summary
Period: 23 November to 22 December 2026 (recording began 1 December 2026)
Solace {}, Linux (WSL), 2 workspaces
Versions covered: 0.2.11 to 0.2.12 (all versions)

PAGES
Used: Board 2, System Review 1
Not used: Workspace, Strategy, Design, Contracts, Delivery, Knowledgebase, Settings

ACTIONS
Used: task: start over 2, start build 1
Refused every time: save design
Not used: {}

RUNS
Work: 3 runs, 1 failed, 1 repeated on the same task
Review: 1 run, 1 stopped

TALKING TO AGENTS
Messages per task: typically 2, at most 3
Questions asked: 1 (answered with an option 1, in writing 0)

SIGNS OF BEING STUCK
Same action refused three times in a row: 1 (save design)
Question unanswered for a day: 1

TOKENS, TYPICAL RUN
Work, claude-opus-5-6, high effort
  Solace 0.2.12: 2 runs, input 1.9M (92% from cache), output 25k, 1 continued an earlier conversation
  Solace 0.2.11: 1 run, input 2.4M (63% from cache), output 25k
Left out: 1 run whose tokens are unknown or incomplete

TOKENS, COMPLETED TASKS
Work by claude-opus-5-6, high effort
  Solace 0.2.12: 1 completed task, typically 6.2M input (81% from cache) and 85k output, 3 runs, 180 changed lines
  Mixed versions: 1 completed task, typically 900 input (56% from cache) and 950 output, 2 runs, 180 changed lines
Left out: 1 completed task no agent worked on

"Typical" is the median: half were higher, half lower."#,
        env!("CARGO_PKG_VERSION"),
        unused.join(", ")
    );
    assert_eq!(text_of(shown), expected);
}

#[test]
fn versions_models_and_efforts_have_their_own_figures() {
    let runs = [
        ("0.2.11", "model-a", "high", 1_000),
        ("0.2.12", "model-a", "high", 2_000),
        ("0.2.12", "model-a", "high", 4_000),
        ("0.2.12", "model-a", "low", 5_000),
        ("0.2.12", "model-b", "high", 6_000),
    ];
    let lines: Vec<String> = runs
        .iter()
        .map(|(version, model, effort, input)| line("2026-12-20", version, run(model, effort, tokens(*input, 0, 0, 10))))
        .collect();
    let text = with_record(&lines, || text_of(reply(&december(None), "Linux").unwrap()));
    let expected = "TOKENS, TYPICAL RUN
Work, model-a, high effort
  Solace 0.2.12: 2 runs, input 3k (0% from cache), output 10
  Solace 0.2.11: 1 run, input 1k (0% from cache), output 10
Work, model-a, low effort
  Solace 0.2.12: 1 run, input 5k (0% from cache), output 10
Work, model-b, high effort
  Solace 0.2.12: 1 run, input 6k (0% from cache), output 10

";
    assert!(text.contains(expected), "{text}");
}

/// A cache figure the agent didn't report isn't shown as zero.
#[test]
fn unknown_and_partial_runs_are_left_out_and_counted() {
    let mut no_cache = tokens(500, 0, 0, 20);
    no_cache["cacheRead"] = Value::Null;
    let mut partial = tokens(9_000_000, 0, 0, 1);
    partial["reported"] = json!("partial");
    let unknown = json!({"input": null, "output": null, "reported": "unknown"});
    let lines: Vec<String> =
        [no_cache, partial, unknown].map(|tokens| line("2026-12-20", "0.2.12", run("model-a", "high", tokens))).to_vec();
    let text = with_record(&lines, || text_of(reply(&december(None), "Linux").unwrap()));
    let expected = "Work, model-a, high effort
  Solace 0.2.12: 1 run, input 500, output 20
Left out: 2 runs whose tokens are unknown or incomplete
";
    assert!(text.contains(expected), "{text}");
}

#[test]
fn a_period_and_a_version_leave_out_the_rest() {
    let entry = |days: i64, version: &str| line(&days_ago(days), version, page("board"));
    let lines = [entry(0, "0.2.12"), entry(29, "0.2.9"), entry(30, "0.2.10"), entry(89, "0.2.9"), entry(90, "0.2.9")];
    with_record(&lines, || {
        let boards = |url: &str| {
            let shown = api(url).unwrap();
            assert_eq!(shown["versions"], json!(["0.2.12", "0.2.10", "0.2.9"]));
            let text = text_of(shown);
            let used = text.split("Used: Board ").nth(1).unwrap_or_else(|| panic!("{text}"));
            used.lines().next().unwrap().to_string()
        };
        assert_eq!(boards("/usage-summary"), "2");
        assert_eq!(boards("/usage-summary?period=30"), "2");
        assert_eq!(boards("/usage-summary?period=90"), "4");
        assert_eq!(boards("/usage-summary?period=all"), "5");
        assert_eq!(boards("/usage-summary?period=all&since=0.2.10"), "2");
        assert_eq!(boards("/usage-summary?period=all&since=0.2.9"), "5");
        let text = text_of(api("/usage-summary?period=all&since=0.2.10").unwrap());
        assert!(text.contains("Versions covered: 0.2.10 to 0.2.12 (since 0.2.10)"), "{text}");
    });
}

#[test]
fn an_empty_record_and_an_empty_choice_each_say_so() {
    let dir = Scratch::new();
    let empty = with_log(&dir.join("log"), || api("/usage-summary")).unwrap();
    assert_eq!(empty, json!({"text": null, "notice": NOTHING, "versions": []}));
    let older = [line("2026-10-01", "0.2.9", page("board"))];
    let unmatched = with_record(&older, || reply(&december(None), "Linux")).unwrap();
    assert_eq!(unmatched, json!({"text": null, "notice": NO_MATCH, "versions": ["0.2.9"]}));
}

#[test]
fn an_empty_and_a_damaged_line_spoil_only_themselves() {
    let good = line("2026-12-20", "0.2.12", page("board"));
    let lines = [good.clone(), String::new(), good[..20].to_string(), "7".to_string(), good];
    let text = with_record(&lines, || text_of(reply(&december(None), "Linux").unwrap()));
    assert!(text.contains("Used: Board 2\n"), "{text}");
}

/// A conversation begun before the period has only its later messages in it.
#[test]
fn a_conversation_begun_before_the_period_counts_all_its_messages() {
    let numbers = BTreeMap::from([(6, 1), (7, 1)]);
    assert_eq!(messages_line(0, &numbers), "Messages per task: typically 7, at most 7");
}

#[test]
fn no_name_of_the_work_reaches_the_summary() {
    let dir = Scratch::new();
    let top = dir.join("zebra-project");
    fs::create_dir_all(top.join(".solace")).unwrap();
    let log = top.join("run.jsonl");
    fs::write(log.with_extension("tokens"), tokens(500, 0, 0, 20).to_string()).unwrap();
    let ran = json!({"id": "r1", "kind": "work", "title": "walrus-task", "outcome": "walrus-task failed", "failed": true, "log": log});
    let model = json!({"id": "m", "agent": "claude", "model": "C:/Users/someone/models/local.gguf"});
    let notes = json!([{"author": "human", "text": "walrus-task please"}]);
    let text = with_log(&dir.join("log"), || {
        crate::board::run_usage::ended(&top, &[ran], 0, &model);
        crate::board::run_usage::message_sent(&top, "task", &notes, None);
        let action = crate::usage::action("POST", "/tasks/t1/actions", &json!({"action": "ship-zebra-project"}));
        crate::usage::acted(&top, action, None);
        let raw = run("/home/someone/models/raw.gguf", "walrus-task", tokens(1, 0, 0, 1));
        crate::usage::record(&top, raw);
        crate::usage::record(&top, run("file:///home/someone/models/x.gguf", "high", tokens(1, 0, 0, 1)));
        crate::usage::record(&top, page("zebra-project"));
        text_of(api("/usage-summary").unwrap())
    });
    for shown in [
        "Work, local.gguf\n",
        "Work, raw.gguf, other effort\n",
        "Work, x.gguf, high effort\n",
        "Used: other 1\n",
        "Messages per task: typically 1",
    ] {
        assert!(text.contains(shown), "{shown} is not in {text}");
    }
    assert!(["zebra", "walrus", "someone", "models/"].iter().all(|word| !text.contains(word)), "{text}");
}

#[test]
fn the_system_says_when_linux_runs_inside_windows() {
    assert_eq!(system_name("linux", "6.6.87.2-microsoft-standard-WSL2"), "Linux (WSL)");
    assert_eq!(system_name("linux", "6.8.0-45-generic"), "Linux");
    assert_eq!(system_name("macos", ""), "macOS");
}

#[test]
fn a_period_over_new_year_names_both_years() {
    assert_eq!(period("2026-12-03", "2027-01-01"), "3 December 2026 to 1 January 2027");
    assert_eq!(period("2027-01-01", "2027-01-01"), "1 January 2027");
}

/// A completed task with one work run on each of `versions`.
fn completed(versions: &[&str], tokens: Value) -> Value {
    let on = |version: &&str| json!({"kind": "work", "model": "model-a", "effort": "high", "version": version, "count": 1});
    let runs: Vec<Value> = versions.iter().map(on).collect();
    json!({"event": "task", "runs": runs, "tokens": tokens, "lines": {"added": 1, "removed": 1}})
}

/// A task open during an update is recorded on the later version, but not all of its runs were on it.
#[test]
fn since_a_version_leaves_out_tasks_with_earlier_runs() {
    let tasks = [
        completed(&["0.2.9"], tokens(1_000, 0, 0, 10)),
        completed(&["0.2.9", "0.2.12"], tokens(2_000, 0, 0, 10)),
        completed(&["0.2.12"], tokens(3_000, 0, 0, 10)),
    ];
    let lines = tasks.map(|task| line(&today(), "0.2.12", task));
    let shown = |url: &str| {
        let text = with_record(&lines, || text_of(api(url).unwrap()));
        text.split_once("TOKENS, COMPLETED TASKS\n").unwrap().1.split("\n\n").next().unwrap().to_string()
    };
    let figures = |input: &str, runs: &str| {
        format!("1 completed task, typically {input} input (0% from cache) and 10 output, {runs}, 2 changed lines")
    };
    let latest = format!("Work by model-a, high effort\n  Solace 0.2.12: {}\n", figures("3k", "1 run"));
    assert_eq!(shown("/usage-summary?since=0.2.12"), format!("{latest}Left out: 2 completed tasks with runs on earlier Solace versions"));
    let all = format!("{latest}  Solace 0.2.9: {}\n  Mixed versions: {}", figures("1k", "1 run"), figures("2k", "2 runs"));
    assert_eq!(shown("/usage-summary"), all);
}

/// The record holds no runs of a task whose agent ran on another computer.
#[test]
fn a_task_run_on_another_computer_has_unknown_tokens() {
    let task = completed(&[], json!({"input": null, "output": null, "reported": "unknown"}));
    let text = with_record(&[line(&today(), "0.2.12", task)], || text_of(api("/usage-summary").unwrap()));
    assert!(text.contains("TOKENS, COMPLETED TASKS\nLeft out: 1 completed task whose tokens are unknown or incomplete\n"), "{text}");
    assert!(!text.contains("no agent worked on"), "{text}");
}
