#[cfg(test)] use crate::cli::routing::unknown_option;
#[cfg(test)] use crate::cli::routing::probe_args;
#[cfg(test)] use crate::cli::routing::next_step;
/// A read command given an option it doesn't take is refused by name.
#[test]
fn an_option_a_command_doesnt_take_is_refused_by_name() {
    let e = unknown_option(&["view", "strategy.update", "--lines", "50..80"]).unwrap().unwrap_err().0;
    assert!(e.starts_with("view has no --lines; --lines belongs to inspect and read. view takes: --bodies, --header"), "{e}");
    let e = unknown_option(&["view", "strategy.update", "--context"]).unwrap().unwrap_err().0;
    assert!(e.contains("`--context` belongs to `inspect`: `inspect <name> --context`"), "{e}");
    assert!(unknown_option(&["read", "a.md", "--lines", "1..2"]).is_none());
    assert!(unknown_option(&["inspect", "a.b", "--context"]).is_none());
    assert!(unknown_option(&["inspect", "a.b", "--lines", "1..2"]).is_none());
    assert!(unknown_option(&["view", "a", "--bodies"]).is_none());
    assert!(unknown_option(&["view", "a", "--header"]).is_none());
    assert!(unknown_option(&["view", "--draft", "x"]).is_none(), "view --draft is in the reference");
    assert!(unknown_option(&["grep", "--x"]).is_none());
}
#[test]
fn probe_args_parse() {
    assert_eq!(probe_args(&["--from", "t", "--trace", "a.b", "c"]).unwrap(), (Some("t"), vec!["a.b", "c"], None));
    assert_eq!(probe_args(&["--in", "parser"]).unwrap(), (None, vec![], Some("parser")));
    assert_eq!(probe_args(&[]).unwrap(), (None, vec![], None));
    assert!(
        probe_args(&["--trace"]).is_err()
            && probe_args(&["--from"]).is_err()
            && probe_args(&["--in"]).is_err()
            && probe_args(&["x"]).is_err()
    );
}

/// D-184: a pass in a work run names the next step, with a test first for a change no test reaches.
#[test]
fn a_pass_names_the_next_step() {
    assert_eq!(next_step(None, true), "Next: if every part of the task is changed, finish with task done.\n");
    assert_eq!(
        next_step(Some("app.two"), true),
        "Next: add a test for app.two; then, if every part of the task is changed, finish with task done.\n"
    );
    assert_eq!(next_step(None, false), "");
    assert_eq!(next_step(Some("app.two"), false), "");
}

/// A check whose task stays missing is refused after the lookup retries.
#[test]
fn a_check_still_reaches_its_project_when_the_task_lookup_misses() {
    let root = crate::testing::Scratch::new().with(&[
        ("solace.toml", "projects = [\"settings\"]\n"),
        ("settings/gleam.toml", "name = \"settings\"\nversion = \"1.0.0\"\ntarget = \"javascript\"\n"),
    ]);
    let found = super::with_root(&root, || {
        crate::board::runs::with_context("gone", "r1", || crate::cli::projects::scoped("settings", &["test".to_string()]))
    });
    assert_eq!(found.unwrap_err().0, "E7001 unknown task");
}

/// A check reaches its project when the task appears while the lookup retries.
#[test]
fn a_task_that_appears_during_the_lookup_retry_reaches_its_project() {
    let root = crate::testing::Scratch::new().with(&[
        ("solace.toml", "projects = [\"settings\"]\n"),
        ("settings/gleam.toml", "name = \"settings\"\nversion = \"1.0.0\"\ntarget = \"javascript\"\n"),
    ]);
    let dir = crate::board::store_dir(&root);
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("t1.json"), r#"{"id":"t1","column":"backlog","home":".","scope":[".","settings"],"runs":[]}"#).unwrap();
    });
    let found = super::with_root(&root, || {
        crate::board::runs::with_context("t1", "r1", || crate::cli::projects::scoped("settings", &["test".to_string()]))
    });
    writer.join().unwrap();
    assert_eq!(found.unwrap(), Some(root.join("settings")));
}

#[test]
fn a_project_outside_a_tasks_scope_names_it_once() {
    let root = crate::testing::Scratch::new().with(&[
        ("solace.toml", "projects = [\"a\", \"b\"]\n"),
        ("a/gleam.toml", "name = \"alpha\"\nversion = \"1.0.0\"\n"),
        ("b/gleam.toml", "name = \"beta\"\nversion = \"1.0.0\"\n"),
    ]);
    let dir = crate::board::store_dir(&root);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t1.json"), r#"{"id":"t1","column":"backlog","home":".","scope":[".","a"],"runs":[]}"#).unwrap();
    let found = super::with_root(&root, || {
        crate::board::runs::with_context("t1", "r1", || crate::cli::projects::scoped("b", &["test".to_string()]))
    });
    let e = found.unwrap_err().0;
    assert!(e.contains("not one of this task's projects (., a). To change a project"), "{e}");
    assert_eq!(e.matches("add it").count(), 1, "{e}");
    assert!(!e.contains("if the task needs it"), "{e}");
}

fn design_test_root() -> (crate::testing::Scratch, String) {
    let root = crate::testing::Scratch::new().with(&[(".solace/board/t1.json", r#"{"id":"t1","column":"backlog"}"#)]);
    crate::board::task_model::open(&root).unwrap();
    crate::board::task_model::adopt_tasks(&root, &root).unwrap();
    let config = || -> Result<serde_json::Value, crate::failure::Failure> {
        Ok(serde_json::json!({
            "models": [{"id":"fake","label":"Fake","agent":"codex","run":["sh"]}],
            "role_models": {"designer": {"default": "fake"}}
        }))
    };
    let rid = crate::tasks::strategy::design_runs_with(&root, "POST", &[], serde_json::json!({"text":"Design it"}), config).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    (root, rid)
}

/// A show that fails records no read, so a change without a successful read is refused.
#[test]
fn a_failed_design_show_does_not_count_as_a_read() {
    let (root, rid) = design_test_root();
    let id = "0123456789abcdef";
    let design = serde_json::json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": id,
        "title": "Home",
        "tab": "ui",
        "elements": [{"id": "root", "type": "screen", "properties": {"width": "fill", "height": "fill"}}]
    });
    crate::design::save(&root, &design, crate::design::Source::Human).unwrap();
    let show: Vec<String> = ["design", "show", id, "--from", "nope"].iter().map(|s| s.to_string()).collect();
    let e = super::with_root(&root, || super::design_run_at(&root, &rid, &show, &mut || Ok(String::new()), 4000)).unwrap_err().0;
    assert!(e.contains("has no element `nope`"), "{e}");
    let propose: Vec<String> = ["design", "propose", id].iter().map(|s| s.to_string()).collect();
    let text =
        serde_json::json!({"operations": [{"op":"set","id":"root","field":"properties","property":"width","value":"hug"}]}).to_string();
    let e = super::with_root(&root, || super::design_run_at(&root, &rid, &propose, &mut || Ok(text.clone()), 4000)).unwrap_err().0;
    assert!(e.starts_with("E7026") && e.contains("design show"), "{e}");
}

/// `design show --project <folder> <id>` records the design, not the option.
#[test]
fn a_design_show_with_project_before_its_id_records_the_id() {
    let (root, rid) = design_test_root();
    let id = "0123456789abcdef";
    let design = serde_json::json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": id,
        "title": "Home",
        "tab": "ui",
        "elements": [{"id": "root", "type": "screen", "properties": {"width": "fill", "height": "fill"}}]
    });
    crate::design::save(&root, &design, crate::design::Source::Human).unwrap();
    let show: Vec<String> = ["design", "show", "--project", ".", id].iter().map(|s| s.to_string()).collect();
    let shown = super::with_root(&root, || super::design_run_at(&root, &rid, &show, &mut || Ok(String::new()), 4000)).unwrap();
    assert!(shown.contains(id), "{shown}");
    let propose: Vec<String> = ["design", "propose", id].iter().map(|s| s.to_string()).collect();
    let text =
        serde_json::json!({"operations": [{"op":"set","id":"root","field":"properties","property":"width","value":"hug"}]}).to_string();
    let reply = super::with_root(&root, || super::design_run_at(&root, &rid, &propose, &mut || Ok(text.clone()), 4000)).unwrap();
    assert_eq!(reply.trim(), "Saved version 2");
    let versions = crate::design::versions(&root, id).unwrap();
    assert_eq!(versions[0]["source"]["kind"], "run");
    assert_eq!(versions[0]["source"]["id"].as_str(), Some(rid.as_str()));
}

/// A design run can ask for the whole design format.
#[test]
fn a_design_run_reads_the_design_format() {
    let (root, rid) = design_test_root();
    let args: Vec<String> = ["design", "schema"].iter().map(|s| s.to_string()).collect();
    let shown = super::with_root(&root, || super::design_run_at(&root, &rid, &args, &mut || Ok(String::new()), 32_000)).unwrap();
    assert!(shown.contains("Element types") && shown.contains("Proposal operations"), "{shown}");
}

/// A design run can try a change without saving a version.
#[test]
fn a_design_run_checks_without_saving() {
    let (root, rid) = design_test_root();
    let id = "0123456789abcdef";
    let design = serde_json::json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": id,
        "title": "Home",
        "tab": "ui",
        "elements": [{"id": "root", "type": "screen", "properties": {"width": "fill", "height": "fill"}}]
    });
    crate::design::save(&root, &design, crate::design::Source::Human).unwrap();
    let versions = crate::design::versions(&root, id).unwrap();
    let show: Vec<String> = ["design", "show", id].iter().map(|s| s.to_string()).collect();
    super::with_root(&root, || super::design_run_at(&root, &rid, &show, &mut || Ok(String::new()), 4000)).unwrap();
    let check: Vec<String> = ["design", "check", id].iter().map(|s| s.to_string()).collect();
    let text =
        serde_json::json!({"operations": [{"op":"set","id":"root","field":"properties","property":"width","value":"hug"}]}).to_string();
    let reply = super::with_root(&root, || super::design_run_at(&root, &rid, &check, &mut || Ok(text.clone()), 4000)).unwrap();
    assert_eq!(reply.trim(), "Would set root (screen) properties.width to \"hug\"");
    assert_eq!(crate::design::show(&root, id).unwrap(), design);
    assert_eq!(crate::design::versions(&root, id).unwrap(), versions);
}

/// `draft` submitted and rejected in a work run, then read with `view --draft`
/// a 10 000-byte page at a time, following each page's `--from` call: the
/// text the pages show, without the line break ending a cut line's page,
/// and how many pages there were.
fn read_in_pages(draft: &str) -> (String, usize) {
    use crate::board::runs::with_context;
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    crate::board::open(&p.root).unwrap();
    let mut t = crate::board::server::api(&p.root, "POST", "/tasks", serde_json::json!({"title": "Drafts"})).unwrap();
    let tid = t["id"].as_str().unwrap().to_string();
    t["runs"] = serde_json::json!([{"id": "run-1", "kind": "work", "state": "running"}]);
    crate::tasks::store::put(&p, &t).unwrap();
    let id = with_context(&tid, "run-1", || {
        assert!(crate::drafts::submit(&p, &["submit", "app.main"], &mut || Ok(draft.to_string()), None).is_err());
        crate::drafts::entries(&p, &tid).unwrap()[0].0.clone()
    });
    let run = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|x| x.to_string()).collect();
        with_context(&tid, "run-1", || {
            crate::cli::routing::with_root(&p.root, || {
                crate::cli::routing::run_options(&args, &mut || Ok(String::new()), None, 10_000, &[])
            })
        })
        .unwrap()
    };
    let mut shown = String::new();
    let mut reply = run(&["view", "--draft", id.as_str()]);
    let mut pages = 1;
    while let Some((text, from)) = reply.split_once(&format!("Next: view --draft {id} --from ")) {
        assert!(reply.len() <= 10_000, "{}", reply.len());
        let from = from.trim();
        shown += if from.contains(':') { text.strip_suffix('\n').unwrap() } else { text };
        reply = run(&["view", "--draft", id.as_str(), "--from", from]);
        pages += 1;
    }
    shown += &reply;
    (shown, pages)
}

/// A draft longer than a reply is shown a page at a time: each page ends
/// with the `--from` call for the next, and the pages add up to the draft.
#[test]
fn a_long_draft_is_read_a_page_at_a_time() {
    let draft = format!("pub fn main(\n{}", "  1 +\n".repeat(3000));
    let (shown, pages) = read_in_pages(&draft);
    assert!(pages > 1);
    assert_eq!(shown, draft);
}

/// A line longer than a whole page goes on from where its page cut it,
/// even inside a character of several bytes.
#[test]
fn a_line_longer_than_a_page_is_read_across_pages() {
    let draft = format!("pub fn main(\n  {}\n  1 +\n{})", "é1 + ".repeat(5000), "  2 +\n".repeat(2000));
    let (shown, pages) = read_in_pages(&draft);
    assert!(pages > 3, "{pages}");
    assert_eq!(shown, draft);
}

#[test]
fn serve_takes_the_apps_start_id_and_handoff() {
    let hex: String = r#"{"server":"a"}"#.bytes().map(|b| format!("{b:02x}")).collect();
    let (port, id, handoff) = super::serve_options(&["--port", "4000", "--start-id", "s1", "--handoff", &hex]).unwrap().unwrap();
    assert_eq!((port, id.as_deref(), handoff), (4000, Some("s1"), serde_json::json!({"server": "a"})));
    assert_eq!(super::serve_options(&[]).unwrap().map(|o| o.0), Some(3030));
    assert!(super::serve_options(&["--port"]).unwrap().is_none());
    assert!(super::serve_options(&["--other", "x"]).unwrap().is_none());
}

/// The reply of a command that fails as an agent sends it, and the error,
/// refused and event entries it leaves in the error log.
fn failed_command(command: &str, run: &mut dyn FnMut(&[String], usize) -> crate::failure::Out) -> (String, [Vec<serde_json::Value>; 3]) {
    use crate::error_log::{Severity, logged, with_log};
    let log = crate::testing::Scratch::new();
    with_log(&log, || {
        let (out, failed) = crate::cli::batching::batch(&[command], 10_000, run);
        assert!(failed, "{command}: {out}");
        (out, [logged(Severity::Error), logged(Severity::Refused), logged(Severity::Event)])
    })
}

#[test]
fn an_agents_everyday_failures_leave_no_entry() {
    if !crate::language::cargo::installed() {
        return;
    }
    let long = format!("write {}.txt", "x".repeat(300));
    for (command, text, reply) in [
        ("view missing_name", "", "E1001 unknown name"),
        ("submit crate.one", "pub fn one() -> i32 {\n    \"one\"\n}\n", "mismatched types"),
        ("test --all", "", "one_is_two"),
        ("read src", "", "io error: Is a directory"),
        ("read src --tail 2", "", "io error: Is a directory"),
        ("write docs", "hi\n", "io error: Is a directory (os error 21)"),
        ("write notes.txt/x", "hi\n", "io error: File exists"),
        ("write", "*** Begin Patch\n*** Add File: notes.txt/x\n+hi\n*** End Patch\n", "io error: File exists"),
        ("write notes.txt/x/y", "hi\n", "io error: Not a directory"),
        ("write a\0b.txt", "hi\n", "unexpected NUL byte"),
        (&long, "hi\n", "io error: File name too long"),
        ("move docs/a.md notes.txt/x/y", "", "io error: Not a directory"),
    ] {
        let (root, _store) =
            crate::testing::rust_project("pub fn one() -> i32 {\n    1\n}\n\n#[test]\nfn one_is_two() {\n    assert_eq!(one(), 2);\n}\n");
        let root = root.with(&[("notes.txt", "a note\n"), ("docs/a.md", "a page\n")]);
        let (out, entries) = run_in(&root, command, text);
        assert!(out.contains(reply), "{command}: {out}");
        assert!(entries.iter().all(Vec::is_empty), "{command}: {entries:?}");
    }
}

#[test]
fn a_store_that_cannot_be_read_is_logged_once_without_its_text() {
    let root = crate::testing::Scratch::new().with(&[(".solace/store.db", &"private_code() ".repeat(100))]);
    let (out, [errors, refused, _]) = run_in(&root, "view private_code", "");
    assert!(out.contains("store error: "), "{out}");
    assert_eq!((errors.len(), refused.len()), (1, 0), "{errors:?} {refused:?}");
    assert_eq!((&errors[0]["action"], &errors[0]["exit"]), (&serde_json::json!("view"), &serde_json::json!(1)));
    assert!(errors[0]["cause"].as_str().is_some_and(|c| c.contains("not a database")), "{}", errors[0]);
    assert!(!errors[0].to_string().contains("private_code"), "{}", errors[0]);
}

#[test]
fn an_unreadable_run_record_is_logged_but_a_missing_one_is_not() {
    let root = crate::testing::Scratch::new().with(&[(".solace/strategy/runs/r1.json", "{\"notes\": private_code()")]);
    let view = |rid: &str| {
        failed_command("view app", &mut |args, _| {
            let words: Vec<&str> = args.iter().map(String::as_str).collect();
            crate::board::strategy_guard(&root, rid, &words).map(|()| String::new())
        })
    };
    let (out, [errors, refused, _]) = view("r1");
    assert!(out.starts_with("E7023"), "{out}");
    assert_eq!((errors.len(), refused.len()), (1, 0), "{errors:?} {refused:?}");
    assert_eq!(errors[0]["code"], "E7023");
    assert!(errors[0]["cause"].as_str().is_some_and(|c| c.starts_with("invalid JSON at line 1")), "{}", errors[0]);
    assert!(!errors[0].to_string().contains("private_code"), "{}", errors[0]);
    let (out, entries) = view("r2");
    assert!(out.starts_with("E7023"), "{out}");
    assert!(entries.iter().all(Vec::is_empty), "{entries:?}");
}

#[test]
fn a_fault_is_reported_with_exit_code_1() {
    let e = crate::cli::routing::command_report(Err(std::io::Error::other("gone").into()), 1000).unwrap_err();
    assert_eq!((e.0.as_str(), e.exit()), ("exit code: 1\nio error: gone", 1));
    assert_eq!(e.cause().as_deref(), Some("gone"));
}

/// `command` with `text`, run in the project at `root` as an agent's is.
fn run_in(root: &std::path::Path, command: &str, text: &str) -> (String, [Vec<serde_json::Value>; 3]) {
    failed_command(command, &mut |args, budget| {
        crate::cli::routing::with_root(root, || crate::cli::routing::run_options(args, &mut || Ok(text.to_string()), None, budget, &[]))
    })
}

#[test]
fn a_run_record_that_is_a_folder_is_logged() {
    let root = crate::testing::Scratch::new().with(&[(".solace/strategy/runs/r1.json/inner", "")]);
    let (out, [errors, refused, _]) =
        failed_command("view app", &mut |_, _| crate::board::strategy_guard(&root, "r1", &["view", "app"]).map(|()| String::new()));
    assert!(out.starts_with("E7023"), "{out}");
    assert_eq!((errors.len(), refused.len()), (1, 0), "{errors:?} {refused:?}");
    assert_eq!(errors[0]["cause"], "Is a directory (os error 21)");
}

#[test]
fn a_write_to_a_folder_or_under_a_file_blocks_no_later_command() {
    for command in ["write docs", "write notes.txt/x"] {
        let p = crate::testing::project(&[("src/app.gleam", "pub fn one() { 1 }\n"), ("docs/a.md", "a page\n"), ("notes.txt", "a note\n")]);
        let (out, _) = run_in(&p.root, command, "hi\n");
        assert!(out.contains("io error: "), "{command}: {out}");
        assert_eq!(std::fs::read_dir(p.root.join(".solace/pending")).map_or(0, |records| records.count()), 0, "{command}");
        let args = ["read".to_string(), "notes.txt".to_string()];
        let read = crate::cli::routing::with_root(&p.root, || {
            crate::cli::routing::run_options(&args, &mut || Ok(String::new()), None, 10_000, &[])
        });
        assert_eq!(read.unwrap(), "a note\n", "{command}");
    }
}

