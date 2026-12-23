use super::*;

#[test]
fn an_entry_goes_after_what_the_log_holds() {
    let root = crate::testing::Scratch::new();
    fs::write(file(&root), "# System reviews\n\n## Earlier\nKept.").unwrap();
    append(&root, "## Security, 2026-11-22\nTasks: t1\n").unwrap();
    assert_eq!(fs::read_to_string(file(&root)).unwrap(), "# System reviews\n\n## Earlier\nKept.\n\n## Security, 2026-11-22\nTasks: t1\n");
}

#[test]
fn appending_to_a_board_with_no_log_creates_it_first() {
    let root = crate::testing::Scratch::new();
    append(&root, "## Code quality, 2026-11-22").unwrap();
    let text = fs::read_to_string(file(&root)).unwrap();
    assert!(text.starts_with(HEADER) && text.ends_with("\n\n## Code quality, 2026-11-22\n"), "{text}");
}

#[test]
fn ensure_keeps_an_existing_log() {
    let root = crate::testing::Scratch::new();
    fs::write(file(&root), "# System reviews\n\n## Kept\n").unwrap();
    ensure(&root).unwrap();
    assert_eq!(fs::read_to_string(file(&root)).unwrap(), "# System reviews\n\n## Kept\n");
}

/// A project at the root, with nothing reviewed yet.
fn reviewed() -> crate::testing::Project {
    crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")])
}

/// A new system review run of `kinds` on a fake reviewer model, its agent not started.
fn review(top: &Path, kinds: &[&str]) -> String {
    let config = reviewer_config(top);
    let kinds: Vec<String> = kinds.iter().map(|k| k.to_string()).collect();
    let run = crate::board::setup::with_config(&config, || begin(top, &kinds).unwrap());
    run["id"].as_str().unwrap().to_string()
}

/// The agent's `review findings` in run `rid`.
fn report(top: &Path, rid: &str, findings: Value) -> Out {
    let mut input = move || -> Out { Ok(findings.to_string()) };
    command(top, rid, &["review", "findings"], &mut input, 100_000)
}

/// The tasks run `rid` filed, in the order it lists them.
fn findings(top: &Path, rid: &str) -> Vec<Value> {
    let run = crate::tasks::strategy::strategy_run(top, rid).unwrap();
    let all = crate::board::task_model::all_tasks(top).unwrap();
    run["findings"].as_array().unwrap().iter().map(|id| all.iter().find(|t| t["id"] == *id).unwrap().clone()).collect()
}

#[test]
fn findings_land_in_planning_under_the_findings_feature_and_are_logged() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security", "code-quality"]);
    let out = report(
        &top,
        &rid,
        json!([
            {"kind": "security", "title": "Check the token", "body": "`auth.check` trusts any token."},
            {"kind": "code-quality", "title": "Split the server", "body": "`server.api` is too long.", "scope": ["."]}
        ]),
    )
    .unwrap();
    let tasks = findings(&top, &rid);
    let feature = crate::tasks::records(&top, "features").into_iter().find(|f| f["findings"] == true).unwrap();
    assert_eq!(feature["state"], "active");
    let titles: Vec<&str> = tasks.iter().map(|t| t["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Check the token", "Split the server"]);
    for t in &tasks {
        assert_eq!((t["column"].as_str(), &t["feature"]), (Some("planning"), &feature["id"]));
        assert!(out.contains(&format!("task:{}", t["id"].as_str().unwrap())), "{out}");
    }
    assert!(tasks[0]["notes"].to_string().contains(&format!("Found by the security review of system review run {rid}")));
    let run = crate::tasks::strategy::strategy_run(&top, &rid).unwrap();
    assert_eq!((run["state"].as_str(), run["outcome"].as_str()), (Some("ended"), Some("finished")));
    let logged = format!(
        "## {}: Security, Code quality\n\n- Version: 1.0.0\n- Findings: task:{}, task:{}\n",
        crate::decisions::today(),
        tasks[0]["id"].as_str().unwrap(),
        tasks[1]["id"].as_str().unwrap()
    );
    let log = fs::read_to_string(file(&top)).unwrap();
    assert!(log.ends_with(&logged), "{log}");
}

/// D-128 point 3 and D-134: a completed findings feature takes the next
/// review's findings, in Planning, and is active again.
#[test]
fn findings_after_the_feature_completed_go_to_it_and_make_it_active() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let mut done = crate::tasks::strategy_api(&top, "POST", &["features"], json!({"title": "Findings", "state": "complete"})).unwrap();
    done["findings"] = json!(true);
    crate::tasks::store::put_record(&top, "features", &done).unwrap();
    let rid = review(&top, &["user-experience"]);
    report(&top, &rid, json!([{"kind": "user-experience", "title": "Name the button", "body": "The Save button has no label."}])).unwrap();
    let tasks = findings(&top, &rid);
    assert_eq!((tasks[0]["feature"].clone(), tasks[0]["column"].as_str()), (done["id"].clone(), Some("planning")));
    assert_eq!(crate::tasks::record(&top, "features", done["id"].as_str().unwrap()).unwrap()["state"], "active");
}

#[test]
fn a_canceled_findings_feature_is_not_reused() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let mut gone = crate::tasks::strategy_api(&top, "POST", &["features"], json!({"title": "Findings", "state": "canceled"})).unwrap();
    gone["findings"] = json!(true);
    crate::tasks::store::put_record(&top, "features", &gone).unwrap();
    let rid = review(&top, &["security"]);
    report(&top, &rid, json!([{"kind": "security", "title": "Check the token", "body": "Any token passes."}])).unwrap();
    let feature = crate::tasks::record(&top, "features", findings(&top, &rid)[0]["feature"].as_str().unwrap()).unwrap();
    assert_ne!(feature["id"], gone["id"]);
    assert_eq!((feature["findings"].as_bool(), feature["state"].as_str()), (Some(true), Some("active")));
}

#[test]
fn a_review_with_no_findings_is_logged_with_none() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    let out = report(&top, &rid, json!([])).unwrap();
    assert!(out.starts_with("No findings were filed."), "{out}");
    assert!(crate::tasks::records(&top, "features").iter().all(|f| f["findings"] != true), "no feature without findings");
    let log = fs::read_to_string(file(&top)).unwrap();
    assert!(log.ends_with(&format!("## {}: Security\n\n- Version: 1.0.0\n- Findings: none\n", crate::decisions::today())), "{log}");
    assert_eq!(crate::tasks::strategy::strategy_run(&top, &rid).unwrap()["state"], "ended");
}

/// One finding outside the review's kinds, or without a body, files none of
/// them and writes no entry, so the agent can resend.
#[test]
fn a_wrong_finding_files_nothing_and_keeps_the_run_open() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    let before = crate::board::task_model::all_tasks(&top).unwrap().len();
    for findings in [
        json!([
            {"kind": "security", "title": "Fine", "body": "Fine."},
            {"kind": "user-experience", "title": "Other", "body": "Other."}
        ]),
        json!([{"kind": "security", "title": "Fine", "body": " "}]),
        json!([{"kind": "security", "title": "Fine", "body": "Fine.", "scope": ["nowhere"]}]),
        json!({"kind": "security"}),
    ] {
        let e = report(&top, &rid, findings).unwrap_err();
        assert!(e.0.starts_with("E7001"), "{}", e.0);
    }
    assert_eq!(crate::board::task_model::all_tasks(&top).unwrap().len(), before);
    assert!(!file(&top).exists() || !fs::read_to_string(file(&top)).unwrap().contains("Findings:"));
    assert_eq!(crate::tasks::strategy::strategy_run(&top, &rid).unwrap()["state"], "running");
}

#[test]
fn a_review_records_its_kinds_once_and_the_version_it_reviews() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    fs::write(top.join("gleam.toml"), "name = \"app\"\nversion = \"1.2.0\"\n").unwrap();
    let kinds = requested_kinds(&top, &json!({"kinds": ["security", "security", "code-quality"]})).unwrap();
    assert_eq!(kinds, ["security", "code-quality"]);
    let rid = review(&top, &["security", "code-quality"]);
    let run = crate::tasks::strategy::strategy_run(&top, &rid).unwrap();
    assert_eq!(run["kind"], crate::board::roles::SYSTEM_REVIEW_RUN);
    assert_eq!((run["context"]["kinds"].clone(), run["context"]["version"].as_str()), (json!(["security", "code-quality"]), Some("1.2.0")));
    assert!(top.join(format!(".solace/system-reviews/{rid}.json")).exists());
    let b = brief(&top, &run, "engineer", "", "");
    assert!(b.contains("for: Security, Code quality") && b.contains("one of security, code-quality"), "{b}");
    assert!(b.contains(crate::board::briefs::FINDINGS_ASK) && b.contains("`review findings`"), "{b}");
}

#[test]
fn an_entry_without_a_version_says_none_is_named() {
    let root = crate::testing::Scratch::new();
    assert_eq!(reviewed_version(&root), None);
    let kinds = vec!["user-experience".to_string()];
    assert_eq!(entry("2026-11-22", &kinds, None, &[], None), "## 2026-11-22: User experience\n\n- Version: none named\n- Findings: none\n");
}

#[test]
fn the_kinds_the_page_sends_are_known() {
    // The System Review page's start body, as `sysreview.start_body` writes it for every kind.
    let body = serde_json::json!({"kinds": ["security", "code-quality", "user-experience", "error-logs", "usage"]});
    let top = crate::testing::Scratch::new().with(&[("solace.toml", USAGE_ON)]);
    assert_eq!(requested_kinds(&top, &body).unwrap(), ["security", "code-quality", "user-experience", "error-logs", "usage"]);
}

#[test]
fn the_log_reads_through_its_route() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    report(&top, &rid, json!([])).unwrap();
    let board = std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let log = board.projects_api("GET", "/system-reviews/log", &json!(null)).unwrap();
    let text = log["text"].as_str().unwrap();
    assert_eq!(text, std::fs::read_to_string(file(&top)).unwrap());
    assert!(text.starts_with("# System reviews\n"), "{text}");
    assert!(text.contains(": Security\n\n- Version: 1.0.0\n- Findings: none\n"), "{text}");
}

/// The log can't take the entry: the agent is told so, the run stays open
/// with its findings filed, and a retry logs them once without filing again.
#[test]
fn a_failed_log_write_keeps_the_run_open_and_a_retry_logs_it_once() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    let _ = fs::remove_file(file(&top));
    fs::create_dir_all(file(&top)).unwrap();
    let sent = json!([{"kind": "security", "title": "Check the token", "body": "`auth.check` trusts any token."}]);
    let e = report(&top, &rid, sent.clone()).unwrap_err();
    assert!(!e.0.contains("logged"), "{}", e.0);
    assert_eq!(crate::tasks::strategy::strategy_run(&top, &rid).unwrap()["state"], "running");
    let filed = findings(&top, &rid);
    assert_eq!(filed.len(), 1);
    let before = crate::board::task_model::all_tasks(&top).unwrap().len();
    fs::remove_dir_all(file(&top)).unwrap();
    let out = report(&top, &rid, sent).unwrap();
    let id = filed[0]["id"].as_str().unwrap();
    assert!(out.contains(&format!("task:{id}")) && out.contains("logged in SYSTEMREVIEWS.md"), "{out}");
    assert_eq!(crate::board::task_model::all_tasks(&top).unwrap().len(), before);
    let run = crate::tasks::strategy::strategy_run(&top, &rid).unwrap();
    assert_eq!((run["state"].as_str(), run["outcome"].as_str()), (Some("ended"), Some("finished")));
    let log = fs::read_to_string(file(&top)).unwrap();
    assert_eq!(log.matches("- Findings:").count(), 1, "{log}");
    assert!(log.ends_with(&format!("- Findings: task:{id}\n")), "{log}");
}

#[test]
fn a_review_that_ended_is_not_filed_or_logged_again() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    let sent = json!([{"kind": "security", "title": "Check the token", "body": "`auth.check` trusts any token."}]);
    report(&top, &rid, sent.clone()).unwrap();
    let before = crate::board::task_model::all_tasks(&top).unwrap().len();
    let out = report(&top, &rid, sent).unwrap();
    assert!(out.contains("logged in SYSTEMREVIEWS.md"), "{out}");
    assert_eq!(crate::board::task_model::all_tasks(&top).unwrap().len(), before);
    assert_eq!(findings(&top, &rid).len(), 1);
    assert_eq!(fs::read_to_string(file(&top)).unwrap().matches("- Findings:").count(), 1);
}

/// The findings feature can't be saved as the first finding reactivates it:
/// the task already written is rolled back, and nothing is logged.
#[test]
fn a_failed_task_write_files_none_and_logs_nothing() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = reviewed();
        let top = crate::scope::top(&p.root);
        let mut done = crate::tasks::strategy_api(&top, "POST", &["features"], json!({"title": "Findings", "state": "complete"})).unwrap();
        done["findings"] = json!(true);
        crate::tasks::store::put_record(&top, "features", &done).unwrap();
        let rid = review(&top, &["security"]);
        let before = crate::board::task_model::all_tasks(&top).unwrap().len();
        let features = crate::tasks::strategy::strategy_dir(&top, "features");
        fs::set_permissions(&features, fs::Permissions::from_mode(0o555)).unwrap();
        let sent = json!([
            {"kind": "security", "title": "Check the token", "body": "`auth.check` trusts any token."},
            {"kind": "security", "title": "Check the key", "body": "`auth.key` is logged."}
        ]);
        let failed = report(&top, &rid, sent);
        fs::set_permissions(&features, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(failed.is_err());
        assert_eq!(crate::board::task_model::all_tasks(&top).unwrap().len(), before);
        let run = crate::tasks::strategy::strategy_run(&top, &rid).unwrap();
        assert_eq!((run["state"].as_str(), &run["findings"]), (Some("running"), &Value::Null));
        assert!(!file(&top).exists() || !fs::read_to_string(file(&top)).unwrap().contains("Findings:"));
    }
}

#[test]
fn the_review_log_is_readable_and_only_solace_writes_it() {
    let s = crate::testing::project(&[("src/main.gleam", "pub fn main() { 1 }\n")]);
    let v: toml::Value = "watch_limit = 100\n".parse().unwrap();
    fs::write(s.root.join("SYSTEMREVIEWS.md"), "# System reviews\n").unwrap();
    assert_eq!(crate::lockdown::paths::tier(&s.root, &v, "SYSTEMREVIEWS.md", None), "protected");
    assert!(!crate::lockdown::settings::settings_file(&s.root, "SYSTEMREVIEWS.md"), "a write is refused, not proposed");
    assert!(crate::testing::dispatch(&s, &v, &["read", "SYSTEMREVIEWS.md"], "").unwrap().contains("# System reviews"));
    let patch = "*** Begin Patch\n*** Update File: SYSTEMREVIEWS.md\n@@\n-# System reviews\n+# Forged\n*** End Patch\n";
    for (args, text) in [
        (vec!["write", "SYSTEMREVIEWS.md"], "# Forged\n"),
        (vec!["write"], patch),
        (vec!["remove", "SYSTEMREVIEWS.md"], ""),
        (vec!["move", "SYSTEMREVIEWS.md", "priv/reviews.md"], ""),
    ] {
        let e = crate::testing::dispatch(&s, &v, &args, text).unwrap_err();
        assert!(e.0.contains("only Solace writes this file"), "{args:?}: {}", e.0);
    }
    assert_eq!(fs::read_to_string(s.root.join("SYSTEMREVIEWS.md")).unwrap(), "# System reviews\n");
    assert!(!s.root.join("priv/reviews.md").exists());
}

/// A Gleam project's files in folder `d` of `root`, with no store yet.
fn gleam_folder(root: &Path, d: &str) {
    fs::create_dir_all(root.join(d).join("src")).unwrap();
    fs::write(root.join(d).join("gleam.toml"), format!("name = \"{}\"\n", d.replace(['/', ' ', '.'], "_"))).unwrap();
}

#[test]
fn setting_up_creates_the_review_log_and_keeps_it() {
    let root = crate::testing::Scratch::new();
    gleam_folder(&root, ".");
    crate::workspace::setup(&root, ".").unwrap();
    let log = root.join("SYSTEMREVIEWS.md");
    assert!(fs::read_to_string(&log).unwrap().starts_with("# System reviews\n"), "a new root gets the log");
    fs::write(&log, "# System reviews\n\n## Kept\n").unwrap();
    gleam_folder(&root, "frontend");
    crate::workspace::setup(&root, "frontend").unwrap();
    assert_eq!(fs::read_to_string(&log).unwrap(), "# System reviews\n\n## Kept\n", "adding a project keeps the log");
}

#[test]
fn adding_a_project_to_a_root_without_the_review_log_creates_it() {
    let root = crate::testing::Scratch::new();
    gleam_folder(&root, "frontend");
    crate::workspace::setup(&root, "frontend").unwrap();
    assert!(fs::read_to_string(root.join("SYSTEMREVIEWS.md")).unwrap().starts_with("# System reviews\n"));
    assert!(!root.join("frontend/SYSTEMREVIEWS.md").exists(), "one log, at the top folder");
}

#[test]
fn reading_the_review_log_from_a_member_reaches_the_top() {
    let root = crate::testing::Scratch::new();
    gleam_folder(&root, ".");
    gleam_folder(&root, "frontend");
    fs::write(root.join("frontend/src/app.gleam"), "pub fn main() { 1 }\n").unwrap();
    crate::workspace::setup(&root, "frontend").unwrap();
    fs::write(root.join("SYSTEMREVIEWS.md"), "# System reviews\n\n## Security\n").unwrap();
    let s = crate::Store::peek(&root.join("frontend")).unwrap();
    let v = crate::lockdown::settings(&root).unwrap();
    let out = crate::testing::dispatch(&s, &v, &["read", "SYSTEMREVIEWS.md"], "").unwrap();
    assert!(out.contains("## Security"), "{out}");
}

#[test]
fn only_an_error_logs_review_is_briefed_on_the_log_and_reads_it() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let briefed = |kinds: &[&str]| {
        let rid = review(&top, kinds);
        let run = crate::tasks::strategy::strategy_run(&top, &rid).unwrap();
        (brief(&top, &run, "", "", ""), rid)
    };
    let read = |rid: &str, what: &str| command(&top, rid, &["review", what], &mut || Ok(String::new()), 100_000);
    let ask = crate::board::briefs::FINDINGS_ASK;
    let instructions = crate::log_review::INSTRUCTIONS;
    let (code, rid) = briefed(&["security"]);
    assert!(code.contains(ask) && !code.contains(instructions), "{code}");
    for what in ["log", "tasks"] {
        assert!(read(&rid, what).unwrap_err().0.starts_with("E7010"), "{what}");
    }
    crate::testing::fail_review(&top, &rid, "task timeout");
    let (log, rid) = briefed(&["error-logs"]);
    assert!(log.contains(instructions) && !log.contains(ask) && log.contains("one of error-logs"), "{log}");
    for what in ["log", "tasks"] {
        read(&rid, what).unwrap();
    }
    crate::testing::fail_review(&top, &rid, "task timeout");
    let (both, _) = briefed(&["security", "error-logs"]);
    assert!(both.contains("these kinds (Security)") && both.contains(instructions), "{both}");
}

#[test]
fn an_error_logs_review_reads_the_open_tasks_its_findings_made() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["error-logs"]);
    let finding = |title: &str| json!({"kind": "error-logs", "title": title, "body": format!("{title}, seen 3 times.")});
    report(&top, &rid, json!([finding("Server stops"), finding("Runs time out")])).unwrap();
    let mut done = findings(&top, &rid)[1].clone();
    assert_eq!(done["column"], "planning");
    done["column"] = json!("complete");
    crate::tasks::store::write(&top, &done).unwrap();
    let next = review(&top, &["error-logs"]);
    let read =
        |a: &[&str]| -> Value { serde_json::from_str(&command(&top, &next, a, &mut || Ok(String::new()), 100_000).unwrap()).unwrap() };
    let open = read(&["review", "tasks"]);
    assert_eq!(open["tasks"].as_array().unwrap().len(), 1, "{open}");
    assert_eq!((open["tasks"][0]["title"].as_str(), open["tasks"][0].get("body")), (Some("Server stops"), None));
    assert_eq!(read(&["review", "tasks", "show", "1"])["tasks"][0]["body"], "Server stops, seen 3 times.");
}

/// What `review` command `line` replies in run `rid`.
fn read_as(top: &Path, rid: &str, line: &str, budget: usize) -> String {
    command(top, rid, &line.split(' ').collect::<Vec<_>>(), &mut || Ok(String::new()), budget).unwrap()
}

/// The tasks `review` command `line` lists in run `rid`.
fn tasks_of(top: &Path, rid: &str, line: &str) -> Vec<Value> {
    let reply: Value = serde_json::from_str(&read_as(top, rid, line, 100_000)).unwrap();
    reply["tasks"].as_array().unwrap().clone()
}

/// A task saved in `column`, closed at `closed`.
fn task_in(top: &Path, title: &str, column: &str, closed: Option<u64>) -> Value {
    let body = json!({"title": title, "body": format!("About {title}.")});
    let mut t = crate::tasks::api::api(top, "POST", &["tasks"], body).unwrap();
    t["column"] = json!(column);
    t["closedTime"] = json!(closed);
    crate::tasks::store::write(top, &t).unwrap();
    t
}

/// 2025-12-01T10:00:00 in UTC.
const CLOSED: u64 = 1_764_583_200;

#[test]
fn an_error_logs_review_reads_closed_tasks_apart_from_open_ones() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    task_in(&top, "Open", "planning", None);
    task_in(&top, "Completed", "complete", Some(CLOSED));
    task_in(&top, "Canceled", "cancelled", Some(CLOSED + 60));
    let mut archived = task_in(&top, "Archived", "complete", Some(CLOSED - 60));
    archived["archivedTime"] = json!(CLOSED);
    crate::tasks::store::write(&top, &archived).unwrap();
    let rid = review(&top, &["error-logs"]);
    let closed = tasks_of(&top, &rid, "review tasks closed");
    let shown: Vec<_> = closed.iter().map(|t| ["title", "state", "closed"].map(|key| t[key].as_str().unwrap())).collect();
    assert_eq!(
        shown,
        [
            ["Canceled", "Canceled", "2025-12-01T10:01:00+00:00"],
            ["Completed", "Complete", "2025-12-01T10:00:00+00:00"],
            ["Archived", "Complete", "2025-12-01T09:59:00+00:00"],
        ]
    );
    assert_eq!(closed[2]["task"], format!("task:{}", archived["id"].as_str().unwrap()));
    assert!(closed.iter().all(|t| t.get("body").is_none() && t.get("reopened").is_none()), "{closed:?}");
    assert_eq!(tasks_of(&top, &rid, "review tasks closed show 2")[0]["body"], "About Completed.");
    let open = tasks_of(&top, &rid, "review tasks");
    assert_eq!(open.iter().map(|t| t["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Open"]);
}

#[test]
fn a_closing_time_compares_with_an_entrys_time() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    task_in(&top, "Completed", "complete", Some(CLOSED));
    let rid = review(&top, &["error-logs"]);
    let closed = tasks_of(&top, &rid, "review tasks closed")[0]["closed"].as_str().unwrap().to_string();
    let dir = top.join("log");
    fs::create_dir_all(&dir).unwrap();
    let last_seen = |time: &str| {
        let entry = json!({"time": time, "severity": "error", "message": "m", "workspace": crate::error_log::as_logged(&top)});
        fs::write(dir.join("error.jsonl"), format!("{entry}\n")).unwrap();
        let reply: Value = serde_json::from_str(&crate::error_log::with_log(&dir, || read_as(&top, &rid, "review log", 100_000))).unwrap();
        reply["groups"][0]["last"].as_str().unwrap().to_string()
    };
    assert!(last_seen("2025-12-01T09:59:59.999999999+00:00") < closed);
    assert!(last_seen("2025-12-01T10:00:00.000000001+00:00") > closed);
}

#[test]
fn a_task_closed_again_says_its_closing_time_is_the_first() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let mut t = task_in(&top, "Reopened", "cancelled", Some(CLOSED));
    let id = t["id"].as_str().unwrap().to_string();
    for action in ["to_planning", "complete"] {
        t = crate::tasks::api::api(&top, "POST", &["tasks", &id, "actions"], json!({"action": action})).unwrap();
    }
    assert_eq!((t["column"].as_str(), t["closedTime"].as_u64()), (Some("complete"), Some(CLOSED)));
    task_in(&top, "Closed between", "complete", Some(CLOSED + 60));
    let rid = review(&top, &["error-logs"]);
    let closed = tasks_of(&top, &rid, "review tasks closed");
    assert_eq!((closed[0]["title"].as_str(), closed[0]["state"].as_str()), (Some("Reopened"), Some("Complete")));
    assert_eq!(closed[0]["closed"], "2025-12-01T10:00:00+00:00");
    let reopened = chrono::DateTime::parse_from_rfc3339(closed[0]["reopened"].as_str().unwrap()).unwrap();
    assert!(reopened.timestamp() as u64 >= t["createdTime"].as_u64().unwrap(), "{reopened}");
}

#[test]
fn an_unfinished_task_of_a_canceled_feature_is_canceled_at_an_unknown_time() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let feature = crate::tasks::strategy_api(&top, "POST", &["features"], json!({"title": "F", "state": "canceled"})).unwrap();
    let mut t = task_in(&top, "Dropped", "planning", None);
    t["feature"] = feature["id"].clone();
    crate::tasks::store::write(&top, &t).unwrap();
    task_in(&top, "Completed", "complete", Some(CLOSED));
    let rid = review(&top, &["error-logs"]);
    let closed = tasks_of(&top, &rid, "review tasks closed");
    assert_eq!(closed.len(), 2, "{closed:?}");
    assert_eq!(["title", "state", "closed"].map(|key| closed[1][key].as_str().unwrap()), ["Dropped", "Canceled", "unknown"]);
    assert!(tasks_of(&top, &rid, "review tasks").is_empty());
}

#[test]
fn a_long_list_of_closed_tasks_comes_in_parts_newest_first() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    for n in 1..=30 {
        task_in(&top, &format!("T{n}"), "complete", Some(n));
    }
    let rid = review(&top, &["error-logs"]);
    let mut line = "review tasks closed".to_string();
    let (mut titles, mut parts) = (vec![], 0);
    loop {
        let text = read_as(&top, &rid, &line, 2000);
        assert!(text.len() <= 2000, "{}", text.len());
        parts += 1;
        let (reply, next) = text.split_once("Next: ").map_or((text.as_str(), None), |(reply, next)| (reply, Some(next.trim())));
        let reply: Value = serde_json::from_str(reply).unwrap();
        titles.extend(reply["tasks"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_string()));
        let Some(next) = next else { break };
        assert!(next.starts_with("review tasks closed "), "{next}");
        line = next.to_string();
    }
    assert!(parts > 1);
    assert_eq!(titles, (1..=30).rev().map(|n| format!("T{n}")).collect::<Vec<_>>());
}

#[test]
fn an_error_logs_review_is_told_how_to_treat_tasks_about_the_same_problem() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["error-logs"]);
    let told = brief(&top, &crate::tasks::strategy::strategy_run(&top, &rid).unwrap(), "", "", "");
    for rule in [
        "Leave out a problem an open task already covers.",
        "`review tasks closed show <numbers>`",
        "Completed, with no entries since: leave the problem out.",
        "Completed, with entries since: you may report it. Name the task (`task:<id>`) and say the problem was seen after it was completed.",
        "Don't say the fix failed: the build with the fix may not have been running yet.",
        "Canceled, with no entries since: leave the problem out.",
        "Canceled, with entries since: you may report it. Name the canceled task",
        "With a `reopened` time: `closed` is only when the task first closed",
        "`closed` is `unknown`: don't report the problem for its old entries alone.",
    ] {
        assert!(told.contains(rule), "{rule}\n{told}");
    }
}

#[test]
fn reviews_are_listed_newest_first_with_how_each_ended() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let at = |rid: &str, started: u64, ended: Option<u64>| {
        let mut run = crate::tasks::strategy::strategy_run(&top, rid).unwrap();
        run["started"] = json!(started);
        if let Some(ended) = ended {
            run["ended"] = json!(ended);
        }
        crate::tasks::strategy::put_run(&top, &run).unwrap();
    };
    let finished = review(&top, &["security", "code-quality"]);
    report(&top, &finished, json!([{"kind": "security", "title": "Check the token", "body": "`auth.check` trusts any token."}])).unwrap();
    at(&finished, 100, Some(150));
    let failed = review(&top, &["security"]);
    crate::testing::fail_review(&top, &failed, "task timeout");
    at(&failed, 200, Some(260));
    let stopped = review(&top, &["security"]);
    crate::tasks::strategy::recover_runs(&top, Some("the app was closed")).unwrap();
    at(&stopped, 300, Some(350));
    let running = review(&top, &["user-experience"]);
    at(&running, 400, None);
    let board = std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let listed = board.projects_api("GET", "/system-reviews", &json!(null)).unwrap();
    let task = findings(&top, &finished)[0]["id"].clone();
    assert_eq!(
        listed,
        json!([
            {"id": running, "state": "running", "outcome": null, "reason": null, "started": 400, "ended": null,
                "kinds": ["user-experience"], "version": "1.0.0", "findings": [], "read": false},
            {"id": stopped, "state": "ended", "outcome": "stopped",
                "reason": "the Solace server restarted while an agent was working because the app was closed",
                "started": 300, "ended": 350, "kinds": ["security"], "version": "1.0.0", "findings": [], "read": false},
            {"id": failed, "state": "ended", "outcome": "failed", "reason": "task timeout", "started": 200, "ended": 260,
                "kinds": ["security"], "version": "1.0.0", "findings": [], "read": false},
            {"id": finished, "state": "ended", "outcome": "finished", "reason": null, "started": 100, "ended": 150,
                "kinds": ["security", "code-quality"], "version": "1.0.0", "findings": [task], "read": false}
        ])
    );
    assert_eq!(fs::read_to_string(file(&top)).unwrap().matches("- Findings:").count(), 1, "only the finished review is logged");
}

#[test]
fn a_second_review_is_refused_until_the_first_ends() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let board = std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let count = || listed(&top).as_array().unwrap().len();
    type End = fn(&Path, &str);
    let ends: [End; 3] = [
        |top, rid| drop(report(top, rid, json!([])).unwrap()),
        |top, rid| crate::testing::fail_review(top, rid, "task timeout"),
        |top, _| drop(crate::tasks::strategy::recover_runs(top, None).unwrap()),
    ];
    for (before, end) in ends.into_iter().enumerate() {
        let rid = review(&top, &["security"]);
        let e = board.projects_api("POST", "/system-reviews", &json!({"kinds": ["security"]})).unwrap_err();
        assert!(e.0.contains("a system review is already running"), "{}", e.0);
        assert_eq!(count(), before + 1, "a refused review records no run");
        end(&top, &rid);
    }
    review(&top, &["security"]);
    assert_eq!(count(), 4);
}

#[test]
fn reviews_started_at_once_leave_one() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let config = reviewer_config(&top);
    let ready = std::sync::Barrier::new(8);
    let started = std::thread::scope(|threads| {
        let starts: Vec<_> = (0..8)
            .map(|_| {
                threads.spawn(|| {
                    crate::board::setup::with_config(&config, || {
                        ready.wait();
                        begin(&top, &["security".to_string()]).is_ok()
                    })
                })
            })
            .collect();
        starts.into_iter().map(|start| start.join().unwrap()).filter(|started| *started).count()
    });
    assert_eq!((started, listed(&top).as_array().unwrap().len()), (1, 1));
}

#[test]
fn release_notes_are_drafted_while_a_review_runs() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    review(&top, &["security"]);
    let config = reviewer_config(&top);
    let text = fs::read_to_string(&config).unwrap() + "\n[role_models.worker]\ndefault = \"fake\"\n";
    fs::write(&config, text).unwrap();
    let notes = || crate::tasks::strategy::start_notes_run(&top, "1.0.0", "Draft the notes.");
    let run = crate::board::setup::with_config(&config, notes).unwrap();
    assert_eq!(run["state"], "running");
}

#[test]
fn a_connected_page_hears_a_review_start_and_end() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let board = || std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let mut stream = crate::board::server::Events::new(board(), None, None);
    assert_eq!(next_reviews(&mut stream), json!([]));
    let rid = review(&top, &["security"]);
    assert_eq!(next_reviews(&mut stream)[0]["state"], "running");
    crate::testing::fail_review(&top, &rid, "task timeout");
    assert_eq!(next_reviews(&mut stream)[0]["outcome"], "failed");
    let mut connected_later = crate::board::server::Events::new(board(), None, None);
    assert_eq!(next_reviews(&mut connected_later)[0]["outcome"], "failed");
}

/// The next list of system reviews `stream` sends.
fn next_reviews(stream: &mut crate::board::server::Events) -> Value {
    use std::io::Read;
    let (mut text, mut buf) = (String::new(), [0; 8192]);
    for _ in 0..50 {
        let n = stream.read(&mut buf).unwrap();
        text.push_str(std::str::from_utf8(&buf[..n]).unwrap());
        let sent = text.split_inclusive("\n\n").filter(|message| message.ends_with("\n\n"));
        let reviews = sent
            .flat_map(str::lines)
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|data| serde_json::from_str::<Value>(data).ok())
            .find_map(|event| event.get("systemReviews").cloned());
        if let Some(reviews) = reviews {
            return reviews;
        }
    }
    panic!("no systemReviews in {text}");
}

/// A settings file whose reviewer role runs a fake model.
fn reviewer_config(top: &Path) -> PathBuf {
    let config = top.join("review-config.toml");
    fs::write(
        &config,
        "[[models]]\nid = \"fake\"\nlabel = \"Fake\"\nagent = \"codex\"\nrun = [\"sh\"]\n\n[role_models.reviewer]\ndefault = \"fake\"\n",
    )
    .unwrap();
    config
}

#[test]
fn reading_marks_the_ended_reviews_for_every_later_connection() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let board = || std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let ended = review(&top, &["security"]);
    crate::testing::fail_review(&top, &ended, "task timeout");
    let running = review(&top, &["security"]);
    let read = |reviews: &Value, rid: &str| reviews.as_array().unwrap().iter().find(|r| r["id"] == rid).unwrap()["read"].clone();
    let mut before = crate::board::server::Events::new(board(), None, None);
    assert_eq!(read(&next_reviews(&mut before), &ended), false, "unread until the page shows it");
    let answer = board().projects_api("POST", "/system-reviews/read", &json!({})).unwrap();
    assert_eq!((read(&answer, &ended), read(&answer, &running)), (json!(true), json!(false)));
    let mut after = crate::board::server::Events::new(board(), None, None);
    assert_eq!(read(&next_reviews(&mut after), &ended), true);
    crate::testing::fail_review(&top, &running, "task timeout");
    let listed = board().projects_api("GET", "/system-reviews", &json!(null)).unwrap();
    assert_eq!((read(&listed, &ended), read(&listed, &running)), (json!(true), json!(false)));
}

#[test]
fn a_review_recorded_without_a_read_mark_counts_as_read() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    crate::testing::fail_review(&top, &rid, "task timeout");
    let mut run = crate::tasks::strategy::strategy_run(&top, &rid).unwrap();
    run.as_object_mut().unwrap().remove("read");
    crate::tasks::strategy::put_run(&top, &run).unwrap();
    let board = std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let listed = board.projects_api("GET", "/system-reviews", &json!(null)).unwrap();
    assert_eq!(listed[0]["read"], true);
}

const USAGE_ON: &str = "[usage]\nreview = true\n";

/// The agent's `review findings --too-little-use` in run `rid`.
fn report_too_little(top: &Path, rid: &str, findings: Value) -> Out {
    command(top, rid, &["review", "findings", "--too-little-use"], &mut || Ok(findings.to_string()), 100_000)
}

#[test]
fn a_usage_review_is_offered_and_starts_only_where_the_setting_is_on() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let board = std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let offered = || board.projects_api("GET", "/system-reviews/kinds", &json!(null)).unwrap();
    let daily = json!({"kinds": ["security", "usage"], "repeat": "daily", "time": "09:00"});
    let four = json!(["security", "code-quality", "user-experience", "error-logs"]);
    for off in ["", "[usage]\nreview = false\n", "[usage]\nreview = \"true\"\n", "broken"] {
        fs::write(top.join("solace.toml"), off).unwrap();
        assert_eq!(offered(), four, "{off}");
        for (path, body) in [("/system-reviews", json!({"kinds": ["usage"]})), ("/system-reviews/schedules", daily.clone())] {
            let e = board.projects_api("POST", path, &body).unwrap_err();
            assert!(e.0.starts_with("E7001") && e.0.contains("doesn't offer a Usage review"), "{off}: {}", e.0);
        }
    }
    assert_eq!(listed(&top), json!([]));
    assert_eq!(board.projects_api("GET", "/system-reviews/schedules", &json!(null)).unwrap(), json!([]));
    fs::write(top.join("solace.toml"), USAGE_ON).unwrap();
    assert_eq!(offered(), json!(["security", "code-quality", "user-experience", "error-logs", "usage"]));
    let added = board.projects_api("POST", "/system-reviews/schedules", &daily).unwrap();
    assert_eq!(added[0]["kinds"], json!(["security", "usage"]));
    let config = reviewer_config(&top);
    let run = crate::board::setup::with_config(&config, || board.projects_api("POST", "/system-reviews", &json!({"kinds": ["usage"]})));
    assert_eq!(run.unwrap()["context"]["kinds"], json!(["usage"]));
}

#[test]
fn a_usage_review_is_briefed_on_the_record_and_reads_it() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let read = |rid: &str, what: &str| command(&top, rid, &["review", what], &mut || Ok(String::new()), 100_000);
    let briefed = |rid: &str| brief(&top, &crate::tasks::strategy::strategy_run(&top, rid).unwrap(), "", "", "");
    let (ask, instructions) = (crate::board::briefs::FINDINGS_ASK, crate::usage_review::INSTRUCTIONS);
    let rid = review(&top, &["security"]);
    assert!(!briefed(&rid).contains(instructions));
    assert!(read(&rid, "usage").unwrap_err().0.starts_with("E7010"));
    assert!(report_too_little(&top, &rid, json!([])).is_err(), "only a Usage review can have too little use to judge");
    crate::testing::fail_review(&top, &rid, "task timeout");
    let rid = review(&top, &["usage"]);
    let told = briefed(&rid);
    assert!(told.contains(instructions) && !told.contains(ask) && !told.contains(crate::log_review::INSTRUCTIONS), "{told}");
    assert!(told.contains("one of usage"), "{told}");
    assert!(read(&rid, "log").unwrap_err().0.starts_with("E7010"));
    for what in ["usage", "tasks"] {
        read(&rid, what).unwrap();
    }
    crate::testing::fail_review(&top, &rid, "task timeout");
    let told = briefed(&review(&top, &["security", "error-logs", "usage"]));
    assert!(told.contains("these kinds (Security)"), "{told}");
    assert!(told.contains(instructions) && told.contains(crate::log_review::INSTRUCTIONS), "{told}");
}

#[test]
fn a_usage_finding_lands_in_planning_and_is_logged() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["usage"]);
    let finding = json!({"kind": "usage", "title": "Explain a refused save", "body": "Refused 9 times in 0.2.12."});
    let e = report_too_little(&top, &rid, json!([finding])).unwrap_err();
    assert!(e.0.starts_with("E7001"), "{}", e.0);
    report(&top, &rid, json!([finding])).unwrap();
    let filed = findings(&top, &rid);
    assert_eq!((filed.len(), &filed[0]["title"], &filed[0]["column"]), (1, &finding["title"], &json!("planning")));
    let log = fs::read_to_string(file(&top)).unwrap();
    assert!(log.ends_with(&format!(": Usage\n\n- Version: 1.0.0\n- Findings: task:{}\n", filed[0]["id"].as_str().unwrap())), "{log}");
}

#[test]
fn too_little_use_to_judge_is_logged_with_how_much_is_recorded() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let today = crate::usage_summary::long_date(&crate::decisions::today());
    crate::error_log::with_log(&p.root.join("error-log"), || {
        let reported = |kinds: &[&str], findings: Value| {
            let rid = review(&top, kinds);
            report_too_little(&top, &rid, findings).unwrap();
            (rid, fs::read_to_string(file(&top)).unwrap())
        };
        let tasks = crate::board::task_model::all_tasks(&top).unwrap().len();
        let (_, log) = reported(&["usage"], json!([]));
        assert!(log.ends_with("- Findings: none. Too little to judge: nothing recorded yet.\n"), "{log}");
        crate::usage::record(&top, json!({"event": "run", "kind": "work", "outcome": "finished"}));
        let (_, log) = reported(&["usage"], json!([]));
        assert!(log.ends_with(&format!("- Findings: none. Too little to judge: 1 day and 1 run recorded since {today}.\n")), "{log}");
        assert_eq!(crate::board::task_model::all_tasks(&top).unwrap().len(), tasks);
        let security = json!([{"kind": "security", "title": "Check the token", "body": "`auth.check` trusts any token."}]);
        let (rid, log) = reported(&["security", "usage"], security);
        let id = findings(&top, &rid)[0]["id"].as_str().unwrap().to_string();
        let logged = format!("- Findings: task:{id}. Usage had too little to judge: 1 day and 1 run recorded since {today}.\n");
        assert!(log.ends_with(&logged), "{log}");
    });
}

#[test]
fn a_retry_after_a_failed_log_write_logs_too_little_use_once() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["usage"]);
    let _ = fs::remove_file(file(&top));
    fs::create_dir_all(file(&top)).unwrap();
    report_too_little(&top, &rid, json!([])).unwrap_err();
    fs::remove_dir_all(file(&top)).unwrap();
    report(&top, &rid, json!([])).unwrap();
    let log = fs::read_to_string(file(&top)).unwrap();
    assert_eq!(log.matches("Too little to judge: nothing recorded yet.").count(), 1, "{log}");
    assert_eq!(log.matches("- Findings:").count(), 1, "{log}");
}

#[test]
fn reviews_started_in_one_second_are_listed_newest_first() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let mut started: Vec<String> = (0..8)
        .map(|_| {
            let rid = review(&top, &["security"]);
            crate::testing::fail_review(&top, &rid, "task timeout");
            rid
        })
        .collect();
    started.reverse();
    let board = std::sync::Arc::new(crate::board::server::Board::new(top.clone(), 0));
    let listed = board.projects_api("GET", "/system-reviews", &json!(null)).unwrap();
    assert_eq!(listed.as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), started);
}

/// A program being started holds a copy of the server lock for a moment, with no server running.
#[test]
fn a_server_lock_held_for_a_moment_does_not_keep_a_review_from_being_logged() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    let held = fsx::try_lock_file(&crate::tasks::server::server_lock(&top)).unwrap().unwrap();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(held);
    });
    let out = report(&top, &rid, json!([])).unwrap();
    holder.join().unwrap();
    assert!(out.contains("logged in SYSTEMREVIEWS.md"), "{out}");
    assert_eq!(crate::tasks::strategy::strategy_run(&top, &rid).unwrap()["state"], "ended");
    assert_eq!(fs::read_to_string(file(&top)).unwrap().matches("- Findings:").count(), 1);
}

#[test]
fn findings_a_stopped_server_left_are_said_to_wait_and_logged_by_the_next() {
    let p = reviewed();
    let top = crate::scope::top(&p.root);
    let rid = review(&top, &["security"]);
    let held = fsx::try_lock_file(&crate::tasks::server::server_lock(&top)).unwrap().unwrap();
    let inbox_of = top.clone();
    let stopper = std::thread::spawn(move || {
        crate::testing::next_message(&inbox_of);
        drop(held);
    });
    let out = report(&top, &rid, json!([])).unwrap();
    stopper.join().unwrap();
    assert_eq!(out, format!("{}\n", crate::tasks::QUEUED));
    assert_eq!(crate::tasks::strategy::strategy_run(&top, &rid).unwrap()["state"], "running");
    crate::tasks::drain(&top);
    assert_eq!(crate::tasks::strategy::strategy_run(&top, &rid).unwrap()["state"], "ended");
    assert_eq!(fs::read_to_string(file(&top)).unwrap().matches("- Findings:").count(), 1);
}
