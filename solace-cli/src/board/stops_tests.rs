use super::*;
use crate::testing::Scratch;
use std::time::Duration;

fn workspace(files: &[(&str, &str)]) -> Scratch {
    Scratch::new().with(&[(".solace/store.db", "")]).with(files)
}

/// Runs `f` in workspace `top` with a log of its own, and returns the events
/// and errors it logged.
fn run_logged(top: &Path, f: impl FnOnce()) -> (Vec<Value>, Vec<Value>) {
    let dir = top.join("log");
    error_log::with_log(&dir, || {
        crate::cli::with_root(top, || {
            f();
            (error_log::logged(Severity::Event), error_log::logged(Severity::Error))
        })
    })
}

fn stops(events: &[Value]) -> Vec<&Value> {
    events.iter().filter(|e| e["message"] == STOPPED).collect()
}

#[test]
fn a_killed_server_is_reported_at_the_next_start() {
    let top = workspace(&[]);
    let mut why = Some(String::new());
    let (events, _) = run_logged(&top, || {
        error_log::log_start("a");
        error_log::log_start("b");
        why = previous_end(&top, "b", &Value::Null);
    });
    assert_eq!(why, None);
    let stopped = stops(&events);
    assert_eq!(stopped.len(), 1, "{events:?}");
    assert_eq!(stopped[0]["server"], "a");
    assert_eq!(stopped[0]["stop"]["reason"], UNEXPECTED);
}

#[test]
fn the_apps_reason_and_output_are_logged_for_the_server_they_name() {
    let top = workspace(&[]);
    let home = std::env::var("HOME").unwrap();
    let reason = "the app replaced it after it exited (signal: 6 (SIGABRT))";
    let handoff = json!({
        "server": "a",
        "reason": reason,
        "ranSeconds": 42,
        "output": ["thread 'main' has overflowed its stack", format!("at {home}/work")],
    });
    let mut why = None;
    let (events, _) = run_logged(&top, || {
        error_log::log_start("a");
        error_log::log_start("b");
        why = previous_end(&top, "b", &handoff);
    });
    assert_eq!(why.as_deref(), Some(reason));
    let stop = &stops(&events)[0]["stop"];
    assert_eq!(stop["reason"], reason);
    assert_eq!(stop["ranSeconds"], 42);
    assert_eq!(stop["output"], json!(["thread 'main' has overflowed its stack", "at ~/work"]));
}

#[test]
fn an_old_reason_is_not_given_for_a_later_crash() {
    let top = workspace(&[]);
    let handoff = json!({"server": "a", "reason": "the app replaced it after it exited (exit status: 1)"});
    let mut why = Some(String::new());
    let (events, _) = run_logged(&top, || {
        error_log::log_start("a");
        error_log::log_start("b");
        previous_end(&top, "b", &handoff);
        error_log::log_start("c");
        why = previous_end(&top, "c", &handoff);
    });
    assert_eq!(why, None);
    let stopped = stops(&events);
    assert_eq!(stopped.len(), 2, "{events:?}");
    assert_eq!((&stopped[1]["server"], &stopped[1]["stop"]["reason"]), (&json!("b"), &json!(UNEXPECTED)));
    assert!(stopped[1]["stop"].get("output").is_none(), "{}", stopped[1]);
}

#[test]
fn a_server_that_logged_its_own_stop_is_not_reported_again() {
    let top = workspace(&[]);
    let mut why = None;
    let (events, _) = run_logged(&top, || {
        error_log::log_start("a");
        log_stopped("board::stops.log_stop", Some("a".into()), json!({"reason": "its window was closed"}));
        error_log::log_start("b");
        why = previous_end(&top, "b", &json!({"server": "a", "reason": "the app replaced it"}));
    });
    assert_eq!(why.as_deref(), Some("its window was closed"));
    assert_eq!(stops(&events).len(), 1, "{events:?}");
}

#[test]
fn a_first_start_reports_no_end() {
    let top = workspace(&[]);
    let mut why = Some(String::new());
    let (events, _) = run_logged(&top, || {
        error_log::log_start("a");
        why = previous_end(&top, "a", &Value::Null);
    });
    assert_eq!(why, None);
    assert!(stops(&events).is_empty(), "{events:?}");
}

#[test]
fn a_stop_names_why_how_long_it_ran_and_its_open_runs() {
    let top = workspace(&[
        (
            ".solace/tasks/t1.json",
            r#"{"id":"t1","column":"assigned","home":".","runs":[{"id":"r1","kind":"work","state":"running"},{"id":"r0","kind":"work","state":"ended"}],"notes":[]}"#,
        ),
        (".solace/strategy/runs/s1.json", r#"{"id":"s1","kind":"strategy","state":"waiting","notes":[],"questions":[]}"#),
    ]);
    let (events, _) = run_logged(&top, || log_stop(&top, MIGRATION, Instant::now() - Duration::from_secs(3)));
    let stop = &stops(&events)[0]["stop"];
    assert_eq!(stop["reason"], MIGRATION);
    assert!(stop["ranSeconds"].as_u64().unwrap() >= 3, "{stop}");
    assert_eq!(
        stop["openRuns"],
        json!([{"task": "t1", "run": "r1", "kind": "work"}, {"run": "s1", "kind": crate::board::roles::STRATEGY_RUN}])
    );
}

#[test]
fn the_apps_errors_are_logged_as_errors() {
    let top = workspace(&[]);
    let (_, errors) = run_logged(&top, || {
        handed_errors(&json!({"errors": ["restarting: couldn't start solace"]}));
        app_error("reloading after a wake: no window");
    });
    let messages: Vec<&Value> = errors.iter().map(|e| &e["message"]).collect();
    assert_eq!(messages, [&json!("restarting: couldn't start solace"), &json!("reloading after a wake: no window")]);
    assert!(errors.iter().all(|e| e["function"] == "solace-app"), "{errors:?}");
}

#[test]
fn a_handoff_is_read_from_hex() {
    let text = r#"{"server":"a","reason":"its window was closed"}"#;
    let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
    assert_eq!(handoff(&hex), json!({"server": "a", "reason": "its window was closed"}));
    assert_eq!(handoff("zz"), Value::Null);
    assert_eq!(handoff("7"), Value::Null);
}

#[test]
fn a_restart_note_gives_the_reason_when_known() {
    let text = "The Solace server restarted";
    assert_eq!(restart_note(text, Some("its window was closed")), "The Solace server restarted because its window was closed");
    assert_eq!(restart_note(text, None), text);
}

#[test]
fn a_kept_conversation_says_why_the_server_restarted() {
    let top =
        workspace(&[(".solace/strategy/runs/s1.json", r#"{"id":"s1","kind":"strategy","state":"waiting","notes":[],"questions":[]}"#)]);
    crate::tasks::strategy::recover_runs(&top, Some("the app was closed")).unwrap();
    let run = crate::tasks::strategy::strategy_run(&top, "s1").unwrap();
    let last = run["notes"].as_array().unwrap().last().unwrap()["text"].clone();
    assert_eq!(last, "The Solace server restarted because the app was closed.");
}

/// Logs the start of server `id` in system start `system`.
fn log_start_in(id: &str, system: Option<&str>) {
    let entry =
        Entry { message: "server started".into(), server: Some(id.into()), system_start: system.map(String::from), ..Entry::default() };
    error_log::log(Severity::Event, entry);
}

/// Why server `a` ended, as returned and as logged, when it began in system
/// start `before` and the next server in `after`.
fn end_between(before: Option<&str>, after: Option<&str>, handoff: &Value) -> (Option<String>, Value) {
    let top = workspace(&[]);
    let mut why = None;
    let (events, _) = run_logged(&top, || {
        log_start_in("a", before);
        log_start_in("b", after);
        why = previous_end(&top, "b", handoff);
    });
    (why, stops(&events)[0]["stop"]["reason"].clone())
}

#[test]
fn a_different_system_start_gives_the_restart_reason() {
    assert_eq!(end_between(Some("one"), Some("two"), &Value::Null), (Some(RESTARTED.into()), json!(RESTARTED)));
}

#[test]
fn the_same_or_an_unknown_system_start_stays_unexpected() {
    for (before, after) in [(Some("one"), Some("one")), (None, Some("two")), (Some("one"), None), (None, None)] {
        assert_eq!(end_between(before, after, &Value::Null), (None, json!(UNEXPECTED)), "{before:?} {after:?}");
    }
}

#[test]
fn the_apps_reason_wins_over_a_system_restart() {
    let reason = "the app replaced it after it exited (exit status: 1)";
    let ended = end_between(Some("one"), Some("two"), &json!({"server": "a", "reason": reason}));
    assert_eq!(ended, (Some(reason.into()), json!(reason)));
}

#[test]
fn a_stop_says_when_the_server_was_last_alive() {
    let top = workspace(&[]);
    let mut alive = None;
    let (events, _) = run_logged(&top, || {
        error_log::log_start("a");
        record_alive(&top, "a");
        alive = last_alive(&top, "a");
        error_log::log_start("b");
        previous_end(&top, "b", &Value::Null);
        error_log::log_start("c");
        previous_end(&top, "c", &Value::Null);
    });
    let stopped = stops(&events);
    assert!(alive.is_some());
    assert_eq!(stopped[0]["stop"]["lastAlive"], json!(alive));
    assert!(stopped[1]["stop"].get("lastAlive").is_none(), "another server's time is not given: {}", stopped[1]);
}

#[test]
fn each_workspace_keeps_one_alive_record_outside_the_log() {
    let (top, other) = (workspace(&[]), workspace(&[]));
    let (events, _) = run_logged(&top, || {
        record_alive(&other, "o");
        record_alive(&top, "a");
        record_alive(&top, "b");
        assert_eq!(last_alive(&top, "a"), None);
        assert!(last_alive(&top, "b").is_some());
        assert!(last_alive(&other, "o").is_some());
        assert_eq!(std::fs::read_dir(top.join("log/alive")).unwrap().count(), 2);
    });
    assert!(events.is_empty(), "{events:?}");
}
