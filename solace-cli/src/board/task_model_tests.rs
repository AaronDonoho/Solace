use super::*;
use crate::board::agents;
use crate::scope;
use crate::testing;
use serde_json::json;
use std::env;
use std::fs;
use crate::board::task_model::store_dir;
use crate::board::task_model::task;
use crate::board::task_model::all_tasks;
use crate::board::task_model::tests::homeless_root as homeless_root_2;
use serde_json::Value;
use crate::board::server::api;
use crate::board::task_model::new_task;
use crate::tasks;
use crate::board::task_model::tests::homeless_root as homeless_root_3;

/// D-129: a home the root lists is a project, one it doesn't is not, and a
/// project list that can't be read counts every home as a project.
#[test]
fn a_home_is_a_project_unless_the_root_lists_otherwise() {
    let root = testing::Scratch::new();
    fs::create_dir_all(root.join("a")).unwrap();
    fs::write(root.join("solace.toml"), "projects = [\"a\"]\n").unwrap();
    assert!(!homeless(&root, "a"));
    assert!(homeless(&root, "b"));
    fs::write(root.join("solace.toml"), "projects = 5\n").unwrap();
    assert!(!homeless(&root, "b"));
}

/// D-82: the default workflow has no `blocked` column.
#[test]
fn tasks_saved_in_blocked_load_as_assigned_and_held() {
    let root = testing::Scratch::new().with(&[
        (".solace/board/t1.json", r#"{"id":"t1","column":"blocked","attention":{"reason":"an agent asked a question","time":1}}"#),
        (".solace/board/t2.json", r#"{"id":"t2","column":"blocked"}"#),
    ]);
    adopt_tasks(&root, &root).unwrap();
    let (a, b) = (task(&root, "t1").unwrap(), task(&root, "t2").unwrap());
    assert_eq!(
        (a["column"].as_str(), a["attention"]["reason"].as_str(), a["attention"]["hold"].as_bool()),
        (Some("assigned"), Some("an agent asked a question"), Some(true))
    );
    assert_eq!((b["column"].as_str(), b["attention"]["hold"].as_bool()), (Some("assigned"), Some(true)));
    // `asked` and `failed` need no target; `finished` does, and a target must exist.
    let default = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/default-board.toml"));
    let w = |text: String| workflow(&text.parse::<toml::Value>().unwrap());
    assert!(w(default.to_string()).is_ok());
    assert!(w(default.replace("finished = \"needs_review\"", "")).is_err());
    assert!(w(default.replace("events = {", "events = { asked = \"missing\",")).is_err());
}
#[test]
fn tasks_move_once_into_the_root_store() {
    let root = testing::Scratch::new()
        .with(&[(".solace/board/t1.json", r#"{"id":"t1","column":"backlog"}"#), (".solace/board/t1/r1.jsonl", "{}\n")]);
    adopt_tasks(&root, &root).unwrap();
    assert!(!root.join(".solace/board/t1.json").exists());
    assert!(root.join(".solace/board/t1/r1.jsonl").exists(), "run logs stay in the project");
    let t = task(&root, "t1").unwrap();
    assert_eq!(t["home"], ".");
    assert_eq!(scope::home(&root, "t1").unwrap(), root.to_path_buf());
    // A leftover copy of a task already moved from this project is dropped, not merged.
    fs::write(root.join(".solace/board/t1.json"), r#"{"id":"t1"}"#).unwrap();
    adopt_tasks(&root, &root).unwrap();
    assert!(!root.join(".solace/board/t1.json").exists());
    assert_eq!(task(&root, "t1").unwrap()["home"], ".");
}
/// The model a run used comes from its log's start event, and an alias's
/// label is the plain text stored with that run.
#[test]
fn a_run_shows_the_model_it_used() {
    let dir = testing::Scratch::new();
    let log = dir.join("log.jsonl");
    fs::write(
        &log,
        "{\"type\":\"assistant\"}\n{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s1\",\"model\":\"claude-opus-5-5\"}\n",
    )
    .unwrap();
    assert_eq!(used_model(&log).as_deref(), Some("claude-opus-5-5"));
    fs::write(&log, "not json\n{\"type\":\"thread.started\",\"thread_id\":\"t1\"}\n").unwrap();
    assert_eq!(used_model(&log), None, "a start event naming no model names none");
    let configured = json!([{"id":"claude-opus","label":"Opus (latest)","agent":"claude","model":"opus"}]);
    let m = agents::merge_from(&configured, &json!({"used":{"claude-opus":"claude-opus-5-5"}}));
    assert_eq!(m[0]["label"], "claude-opus-5-5", "a record from before labels shows its model id");
    assert_eq!(m[0]["model"], "opus", "the alias is what runs");
    let listed = json!([configured[0], {"id":"claude-opus-5-5","label":"Opus 5.5","agent":"claude","model":"claude-opus-5-5"}]);
    let m = agents::merge_from(&listed, &json!({"used":{"claude-opus":{"model":"claude-opus-5-5","label":"Opus 5.5"}}}));
    assert_eq!(m[0]["label"], "Opus 5.5", "the stored label names it");
    let own = agents::merge_from(
        &json!([{"id":"local","label":"Local: Strata Swift","agent":"claude","model":"swift-iq3_xxs","configured":true}]),
        &json!({"used":{"local":{"model":"swift-iq2_xs","label":"Swift IQ2"}}}),
    );
    assert_eq!(own[0]["label"], "Local: Strata Swift", "a model with its own name shows it, not what an older run used");
}

/// D-160: a task keeps no project only when the root is no project.
#[test]
fn a_task_stays_without_a_project_when_the_root_is_none() {
    let root = testing::Scratch::new().with(&[
        ("solace.toml", "projects = [\"sub\"]\n"),
        (".solace/tasks/t1.json", r#"{"id":"t1","column":"backlog","home":"web","scope":["web"],"runs":[],"notes":[]}"#),
    ]);
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!((t["home"].as_str(), t["noProject"].as_bool()), (Some("web"), Some(true)), "{t}");
    assert!(task(&root, "t1").unwrap()["noProject"] == true, "it opens from the root");
}

/// A root that is a project listing `sub`, with task t1 at home in `web`, no
/// project: its folder is in the root's board, where its runs wrote.
pub(crate) fn homeless_root() -> testing::Scratch {
    testing::Scratch::new().with(&[
        ("solace.toml", "projects = [\"sub\"]\n"),
        (".solace/store.db", ""),
        (".solace/tasks/t1.json", r#"{"id":"t1","column":"backlog","home":"web","scope":["sub","web"],"runs":[],"notes":[]}"#),
        (".solace/board/t1/log", ""),
        ("sub/.solace/keep", ""),
    ])
}

/// D-160: a task whose home is no project is re-homed on load to the first
/// project of its scope, keeping only the projects of it, with a note naming the
/// move and the dropped folder, and its folder moves as a scope change moves it.
#[test]
fn a_homeless_task_is_rehomed_to_the_first_project_of_its_scope() {
    let root = homeless_root_2();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!((t["home"].as_str(), t["scope"].clone(), t["noProject"].is_null()), (Some("sub"), json!(["sub"]), true), "{t}");
    let path = store_dir(&root).join("t1.json");
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains(r#""home": "sub""#), "{saved}");
    let loaded = read_task(&root, &path).unwrap();
    let notes = loaded["notes"].to_string();
    assert!(notes.contains("Moved from `web` to `sub`") && notes.contains("Dropped `web` from its projects"), "{loaded}");
    assert!(root.join("sub/.solace/board/t1").is_dir(), "its folder moved to the new home");
    assert!(!root.join(".solace/board/t1").exists(), "and left the root");
    assert_eq!(task(&root.join("sub"), "t1").unwrap()["home"], "sub", "it opens from its new home");
}

/// D-160: a task with a run still live is not re-homed: the agent works from the
/// task's folder, so the load leaves it marked until the run ends.
#[test]
fn a_homeless_task_with_a_live_run_is_not_rehomed() {
    let root = homeless_root_3();
    fs::write(
        store_dir(&root).join("t1.json"),
        concat!(
            r#"{"id":"t1","column":"assigned","home":"web","scope":["sub","web"],"#,
            r#""runs":[{"id":"r1","kind":"work","state":"running"}],"notes":[]}"#,
        ),
    )
    .unwrap();
    let mut t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!((t["home"].as_str(), t["noProject"].as_bool()), (Some("web"), Some(true)), "{t}");
    assert!(root.join(".solace/board/t1").is_dir(), "its folder stays where the run works");
    t["runs"][0]["state"] = json!("ended");
    fs::write(store_dir(&root).join("t1.json"), t.to_string()).unwrap();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!(t["home"].as_str(), Some("sub"), "and it re-homes once the run ends");
}

/// D-160: a task with no project in its scope goes to the root, and its scope
/// becomes the root alone.
#[test]
fn a_task_with_no_project_in_its_scope_goes_to_the_root() {
    let root = homeless_root_3();
    fs::write(store_dir(&root).join("t1.json"), r#"{"id":"t1","column":"backlog","home":"web","scope":["web"],"runs":[],"notes":[]}"#)
        .unwrap();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!((t["home"].as_str(), t["scope"].clone()), (Some("."), json!(["."])), "{t}");
    let path = store_dir(&root).join("t1.json");
    let loaded = read_task(&root, &path).unwrap();
    assert!(loaded["notes"].to_string().contains("Moved from `web` to `.`"), "{loaded}");
}

/// D-160: the mark comes from the home on each load, so a `noProject` saved by
/// an older build is dropped: a task at the root lists and opens unmarked.
#[test]
fn a_saved_no_project_mark_is_dropped_on_load() {
    let root = homeless_root_3();
    fs::write(
        store_dir(&root).join("t1.json"),
        r#"{"id":"t1","column":"backlog","home":".","scope":["."],"noProject":true,"runs":[],"notes":[]}"#,
    )
    .unwrap();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert!(t["noProject"].is_null(), "listed unmarked: {t}");
    assert!(task(&root, "t1").unwrap()["noProject"].is_null(), "opens unmarked");
}

/// A project list that can't be read counts every home as a project: no task is
/// marked and none is re-homed while the list is unreadable.
#[test]
fn an_unreadable_project_list_marks_no_task() {
    let root = homeless_root_3();
    fs::write(root.join("solace.toml"), "projects = 5\n").unwrap();
    // A task that needs no workflow reads whole, so the listing reaches it.
    fs::write(
        store_dir(&root).join("t1.json"),
        r#"{"id":"t1","column":"backlog","home":"web","scope":["sub","web"],"closedTime":null,"runs":[],"notes":[]}"#,
    )
    .unwrap();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert!(t["noProject"].is_null(), "{t}");
    assert_eq!(t["home"], "web", "and stays where it is");
}

/// The cause of task:59d0b7ae77d161d9: a change on a task with no project saved
/// the mark into its file, where it stayed. The load re-homes the task and the
/// change saves no mark (D-160).
#[test]
fn a_change_on_a_homeless_task_saves_no_mark() {
    let p = testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n"), ("solace.toml", "projects = [\"sub\"]\n")]);
    let root = p.root.clone();
    fs::create_dir_all(root.join("sub/.solace")).unwrap();
    let mut t = new_task("Orphan", "", &json!("backlog"), 1.);
    t["home"] = json!("web");
    t["scope"] = json!(["web"]);
    tasks::put(&p.store, &t).unwrap();
    let tid = t["id"].as_str().unwrap().to_string();
    let path = store_dir(&root).join(format!("{tid}.json"));
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    v["noProject"] = json!(true);
    fs::write(&path, v.to_string()).unwrap();
    let t = api(&root, "POST", &format!("/tasks/{tid}/actions"), json!({"action": "plan"})).unwrap();
    assert_eq!(t["home"], ".", "the load re-homes it to the root");
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("noProject"), "{saved}");
    let loaded = read_task(&root, &path).unwrap();
    assert!(loaded["notes"].to_string().contains("Moved from `web` to `.`"), "{loaded}");
}

/// The model pick follows the role of the action a column starts with:
/// Investigate in Planning, the work run in Assigned and the review in Review.
#[test]
fn workflow_names_each_columns_main_role() {
    let w = super::workflow(&toml::Value::Table(Default::default())).unwrap();
    let role = |id: &str| w["columns"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["role"].as_str().unwrap().to_string();
    assert_eq!(role("planning"), "investigator");
    assert_eq!(role("assigned"), "worker");
    assert_eq!(role("needs_review"), "reviewer");
    assert_eq!(role("backlog"), "");
    assert_eq!(role("complete"), "");
}

/// The workflow names no action role: the picker alone chooses the action's
/// model.
#[test]
fn workflow_names_no_action_role() {
    let w = super::workflow(&toml::Value::Table(Default::default())).unwrap();
    assert!(w.get("roles").is_none());
}

/// A list, and so every stream's tasks, carries only the run fields a page
/// reads; opening the task still shows its runs whole.
#[test]
fn a_listed_task_keeps_only_the_run_fields_a_page_reads() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let mut t = new_task("Sized", "", &json!("backlog"), 1.);
    let id = t["id"].as_str().unwrap().to_string();
    t["runs"] = json!([{
        "id":"r1","kind":"work","state":"running","model":"m","effort":"high","log":"/l",
        "outcome":null,"started":1,"ended":null,"used":{"m":"m1"},"failed":false,
        "changes":["app.main"],"context":{"page":"design"},"notes":["old"],
    }]);
    crate::tasks::put(&p.store, &t).unwrap();
    let listed = listed(&p.root).unwrap().into_iter().find(|t| t["id"] == id.as_str()).unwrap();
    assert_eq!(
        listed["runs"][0],
        json!({"id":"r1","kind":"work","state":"running","model":"m","effort":"high","log":"/l",
                "outcome":null,"started":1,"ended":null,"used":{"m":"m1"},"failed":false}),
        "{listed}"
    );
    let opened = read_task_api(&p.root, &["tasks", id.as_str()]).unwrap();
    assert_eq!(opened["runs"][0]["changes"], json!(["app.main"]), "{opened}");
}

#[test]
fn a_discussion_note_holds_attention() {
    let w = workflow(&toml::Value::Table(Default::default())).unwrap();
    let mut t = new_task("Talk", "", &w["columns"][0]["id"], 1.);
    t["runs"] = json!([{"id":"r1","kind":"discuss","state":"running"}]);
    message(&w, &mut t, &json!({"kind":"agent","task":"t","run":"r1","command":"note","text":"Hello."})).unwrap();
    assert_eq!(t["runs"][0]["state"], "waiting");
    assert_eq!(t["attention"]["reason"], DISCUSSION_WAITING);
    assert_eq!(t["attention"]["hold"], true);
}

#[test]
fn resuming_a_waiting_discussion_keeps_its_attention() {
    let w = workflow(&toml::Value::Table(Default::default())).unwrap();
    let mut t = new_task("Talk", "", &w["columns"][0]["id"], 1.);
    t["runs"] = json!([{"id":"r1","kind":"discuss","state":"waiting"}]);
    t["questions"] = json!([]);
    t["attention"] = json!({"reason":DISCUSSION_WAITING,"time":1,"hold":true});
    continue_answered(&mut t);
    assert_eq!(t["runs"][0]["state"], "waiting");
    assert_eq!(t["attention"]["hold"], true);
}

#[test]
fn an_answer_reply_holds_only_the_waiting_runs_answers() {
    let w = workflow(&toml::Value::Table(Default::default())).unwrap();
    let mut t = new_task("Ask", "", &w["columns"][0]["id"], 1.);
    t["runs"] = json!([{"id":"r1","kind":"work","state":"waiting","answers_before":1},{"id":"r2","kind":"work","state":"ended"}]);
    t["questions"] = json!([
        {"id":"q1","run":"r2","text":"Old?","options":["a"],"answer":"a"},
        {"id":"q2","run":"r1","text":"New?","options":["a"],"answer":"a"}
    ]);
    continue_answered(&mut t);
    assert_eq!(t["runs"][0]["state"], "running");
    assert_eq!(t["runs"][0]["reply"], json!({"questions":[{"id":"q2","text":"New?","answer":"a"}],"text":null}));
    assert_eq!(t["questions"].as_array().unwrap().len(), 2);
}

#[test]
fn an_answer_reply_names_a_settings_proposal_by_its_file() {
    let w = workflow(&toml::Value::Table(Default::default())).unwrap();
    let mut t = new_task("Settings", "", &w["columns"][0]["id"], 1.);
    t["runs"] = json!([{"id":"r1","kind":"work","state":"waiting"}]);
    t["questions"] = json!([{"id":"s1","run":"r1","text":"Change app/AGENTS.md","options":["Approve","Reject"],
        "answer":"Approved and written","settings":{"file":"AGENTS.md","project":".","base":"old","proposed":"new"}}]);
    continue_answered(&mut t);
    let expected = json!({
        "questions": [{"id":"s1","text":"Change app/AGENTS.md","answer":"Approved and written","settings":{"file":"AGENTS.md"}}],
        "text": null
    });
    assert_eq!(t["runs"][0]["reply"], expected);
}

#[test]
fn an_answered_decision_proposal_wakes_its_discussion() {
    let w = workflow(&toml::Value::Table(Default::default())).unwrap();
    let mut t = new_task("Discuss", "", &w["columns"][0]["id"], 1.);
    t["runs"] = json!([{"id":"r1","kind":"discuss","state":"running"}]);
    let question = json!({"id":"d1","text":"Record decision \"A\"","options":["Approve","Reject"],
        "settings":{"decision":{"title":"A","body":"Do A.\nWhy: a."}}});
    message(&w, &mut t, &json!({"kind":"settings","task":"t1","run":"r1","question":question})).unwrap();
    assert_eq!(t["runs"][0]["state"], "waiting");
    t["questions"][0]["answer"] = json!("Approved and added D-1 A");
    continue_answered(&mut t);
    assert_eq!(t["runs"][0]["state"], "running");
    assert_eq!(t["runs"][0]["reply"]["questions"][0]["answer"], "Approved and added D-1 A");
    message(&w, &mut t, &json!({"kind":"agent","task":"t1","run":"r1","command":"note","text":"Noted."})).unwrap();
    continue_answered(&mut t);
    assert_eq!(t["runs"][0]["state"], "waiting", "a discussion waiting for a note stays waiting");
}

#[test]
fn a_task_keeps_its_local_fields_out_of_the_shared_file() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let mut t = new_task("Shared", "", &json!("backlog"), 1.);
    note(&mut t, "human", None, "private");
    t["questions"] = json!([{"id":"q1","text":"Which?"}]);
    t["runs"] = json!([{"id":"r1","kind":"work","state":"ended"}]);
    t["stamps"] = json!({"approved":{"by":"human","time":1}});
    t["attention"] = json!({"reason":"needs a human","time":1});
    let id = t["id"].as_str().unwrap().to_string();
    crate::tasks::put(&p.store, &t).unwrap();
    let path = store_dir(&p.root).join(format!("{id}.json"));
    let shared: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for key in ["notes", "questions", "runs", "stamps", "attention", "model", "effort", "paused_from", "finished", "settleFailed"] {
        assert!(shared.get(key).is_none(), "{key} in {shared}");
    }
    let loaded = read_task(&p.root, &path).unwrap();
    assert_eq!(loaded["notes"][0]["text"], "private");
    assert_eq!(loaded["questions"][0]["id"], "q1");
    assert_eq!(loaded["runs"][0]["id"], "r1");
    assert_eq!(loaded["stamps"]["approved"]["by"], "human");
    assert_eq!(loaded["attention"]["reason"], "needs a human");
}

#[test]
fn a_shared_task_alone_loads_with_empty_conversations_and_can_be_edited() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let path = store_dir(&p.root).join("t1.json");
    fs::create_dir_all(store_dir(&p.root)).unwrap();
    let shared = json!({
        "id":"t1","title":"From a clone","body":"","column":"backlog","rank":1.0,
        "links":[],"scope":["."],"home":".","feature":null,"milestone":null,
        "dependsOn":[],"createdTime":1,"closedTime":null,"archivedTime":null,"techDebt":false
    });
    fs::write(&path, shared.to_string()).unwrap();
    let t = read_task(&p.root, &path).unwrap();
    assert_eq!(t["notes"], json!([]));
    assert_eq!(t["questions"], json!([]));
    assert_eq!(t["runs"], json!([]));
    assert_eq!(t["stamps"], json!({}));
    for key in ["model", "effort", "paused_from", "attention", "finished", "settleFailed"] {
        assert!(t[key].is_null(), "{key} in {t}");
    }
    crate::tasks::store::update(&p.root, "t1", |t| {
        t["title"] = json!("Edited");
        Ok(())
    })
    .unwrap();
    let again = read_task(&p.root, &path).unwrap();
    assert_eq!(again["title"], "Edited");
}

#[test]
fn adopting_an_old_task_splits_its_local_fields() {
    let root = testing::Scratch::new().with(&[(
        ".solace/board/t1.json",
        concat!(
            r#"{"id":"t1","column":"backlog","#,
            r#""notes":[{"author":"human","text":"private"}],"#,
            r#""questions":[{"id":"q1"}],"runs":[{"id":"r1","state":"ended"}],"#,
            r#""stamps":{"approved":{"by":"human"}},"attention":{"reason":"needs a human"}}"#,
        ),
    )]);
    adopt_tasks(&root, &root).unwrap();
    let path = store_dir(&root).join("t1.json");
    let shared: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(shared.as_object().unwrap().keys().all(|k| SHARED_FIELDS.contains(&k.as_str())), "{shared}");
    let local: Value = serde_json::from_slice(&fs::read(local_path(&path)).unwrap()).unwrap();
    assert_eq!(local["notes"][0]["text"], "private");
    assert_eq!(local["runs"][0]["id"], "r1");
    let loaded = read_task(&root, &path).unwrap();
    assert_eq!(loaded["notes"][0]["text"], "private");
    assert_eq!(loaded["questions"][0]["id"], "q1");
    assert_eq!(loaded["runs"][0]["id"], "r1");
    assert_eq!(loaded["stamps"]["approved"]["by"], "human");
    assert_eq!(loaded["attention"]["reason"], "needs a human");
}

/// Workflow events go to the local log, tagged with the project they belong to.
#[test]
fn a_workflow_event_goes_to_the_local_log_under_its_project() {
    let p = testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let top = scope::top(&p.root);
    let w = flow(&p.root).unwrap();
    event(&p.store, json!({"workflow": w})).unwrap();
    let db = crate::tasks::events(&top).unwrap();
    let (project, data): (String, String) =
        db.query_row("SELECT project,data FROM events ORDER BY seq DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(project, ".");
    assert_eq!(serde_json::from_str::<Value>(&data).unwrap()["workflow"], w);
    let old: i64 =
        p.store.db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='board_events'", [], |r| r.get(0)).unwrap();
    assert_eq!(old, 0, "the shared store still has a board event table");
}

/// D-160 point 6: a project taken off the board with its store kept keeps its
/// tasks; adding it back puts them in its lane again.
#[test]
fn a_task_of_a_project_off_the_board_keeps_its_home() {
    let root = homeless_root();
    fs::create_dir_all(root.join("web/.solace")).unwrap();
    fs::write(root.join("web/.solace/store.db"), "").unwrap();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!((t["home"].as_str(), t["scope"].clone(), t["noProject"].as_bool()), (Some("web"), json!(["sub", "web"]), Some(true)), "{t}");
    assert!(!t["notes"].to_string().contains("Moved from"), "{t}");
    assert!(root.join(".solace/board/t1").is_dir(), "its folder stays");
    fs::write(root.join("solace.toml"), "projects = [\"sub\", \"web\"]\n").unwrap();
    let back = tasks(&root.join("web")).unwrap();
    assert_eq!(back.iter().map(|t| (t["id"].as_str(), t["noProject"].is_null())).collect::<Vec<_>>(), vec![(Some("t1"), true)]);
}

/// A task whose agent the restart stopped says why the server stopped, when known.
#[test]
fn a_restarted_tasks_note_gives_why_the_server_stopped() {
    let root =
        testing::Scratch::new().with(&[("gleam.toml", "name = \"p\"\nversion = \"1.0.0\"\n"), ("src/app.gleam", "pub fn main() { 1 }\n")]);
    crate::import(&root).unwrap();
    let task = r#"{"id":"t1","column":"assigned","home":".","runs":[{"id":"r1","kind":"investigate","state":"running"}],"notes":[]}"#;
    fs::create_dir_all(store_dir(&root)).unwrap();
    fs::write(store_dir(&root).join("t1.json"), task).unwrap();
    recover_project(&root, false, Some("its window was closed")).unwrap();
    let t = all_tasks(&root).unwrap().into_iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!(t["attention"]["reason"], "the Solace server restarted while an agent was working because its window was closed");
}

/// A new task titled `title` with the note "Keep me": its id.
fn noted_task(root: &Path, title: &str) -> String {
    let t = api(root, "POST", "/tasks", json!({"title": title})).unwrap();
    let id = t["id"].as_str().unwrap().to_string();
    tasks::update(root, &id, |t| {
        note(t, "human", None, "Keep me");
        Ok(())
    })
    .unwrap();
    id
}

/// D-269: whatever is wrong with the local file, a new title and an agent's
/// note are refused with the reason and both files keep their bytes.
#[test]
fn a_change_to_a_task_with_a_damaged_local_file_is_refused() {
    let p = testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let id = noted_task(&p.root, "Fix checkout");
    let path = store_dir(&p.root).join(format!("{id}.json"));
    let (shared, whole) = (fs::read(&path).unwrap(), fs::read(local_path(&path)).unwrap());
    for (bad, why) in
        [("{", "EOF"), ("", "EOF"), ("null", "holds no task"), ("[]", "holds no task"), (r#"{"notes":"x"}"#, "`notes` is not a list")]
    {
        fs::write(local_path(&path), bad).unwrap();
        let edit = api(&p.root, "PATCH", &format!("/tasks/{id}"), json!({"title": "Edited"})).unwrap_err().0;
        let message = json!({"id": "m1", "kind": "note", "task": id, "author": "agent", "text": "Done"});
        let noted = tasks::server::apply(&p.root, &message).unwrap_err().0;
        for e in [edit, noted] {
            assert!(e.contains("notes, questions and runs can't be read") && e.contains(why), "{bad}: {e}");
        }
        assert_eq!(fs::read_to_string(local_path(&path)).unwrap(), bad);
        assert_eq!(fs::read(&path).unwrap(), shared, "{bad}");
    }
    fs::write(local_path(&path), whole).unwrap();
    let t = api(&p.root, "PATCH", &format!("/tasks/{id}"), json!({"title": "Edited"})).unwrap();
    assert_eq!((t["title"].as_str(), t["notes"][0]["text"].as_str()), (Some("Edited"), Some("Keep me")));
}

/// D-269: the damaged task keeps its card, and opening it says why it can't be read.
#[test]
fn a_task_with_a_damaged_local_file_is_listed_beside_the_others() {
    let p = testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let (bad, good) = (noted_task(&p.root, "Fix checkout"), noted_task(&p.root, "Add search"));
    let column = task(&p.root, &bad).unwrap()["column"].clone();
    testing::damage_local_file(&p.root, &bad);
    let listed = api(&p.root, "GET", "/tasks", json!({})).unwrap();
    let card = |id: &str| listed.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!((card(&bad)["title"].as_str(), &card(&bad)["column"]), (Some("Fix checkout"), &column));
    assert_eq!(card(&good)["title"], "Add search");
    let e = api(&p.root, "GET", &format!("/tasks/{bad}"), json!({})).unwrap_err().0;
    assert!(e.contains("can't be read") && e.contains("EOF"), "{e}");
    assert_eq!(api(&p.root, "GET", &format!("/tasks/{good}"), json!({})).unwrap()["notes"][0]["text"], "Keep me");
}

/// A local file readable again by the time a listed task is saved keeps its notes.
#[test]
fn a_task_listed_while_damaged_is_never_saved() {
    let p = testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let id = noted_task(&p.root, "Fix checkout");
    let local = local_path(&store_dir(&p.root).join(format!("{id}.json")));
    let whole = fs::read(&local).unwrap();
    testing::damage_local_file(&p.root, &id);
    let listed = all_tasks(&p.root).unwrap().remove(0);
    fs::write(&local, &whole).unwrap();
    let e = tasks::store::write(&p.root, &listed).unwrap_err().0;
    assert!(e.contains("can't be read"), "{e}");
    assert_eq!(fs::read(&local).unwrap(), whole);
    assert_eq!(task(&p.root, &id).unwrap()["notes"][0]["text"], "Keep me");
}

/// D-269: a feature stays active while its damaged task is unfinished, and
/// deleting it changes neither the feature nor any of its tasks.
#[test]
fn a_damaged_task_holds_its_feature() {
    let p = testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let f = tasks::strategy_api(&p.root, "POST", &["features"], json!({"title": "Search", "state": "active"})).map_err(|e| e.1.0).unwrap();
    let fid = f["id"].as_str().unwrap();
    let (bad, good) = (noted_task(&p.root, "Fix checkout"), noted_task(&p.root, "Add search"));
    for id in [&bad, &good] {
        api(&p.root, "PATCH", &format!("/tasks/{id}"), json!({"feature": fid})).unwrap();
    }
    testing::damage_local_file(&p.root, &bad);
    tasks::update(&p.root, &good, |t| {
        t["column"] = json!("complete");
        Ok(())
    })
    .unwrap();
    assert_eq!(tasks::record(&p.root, "features", fid).unwrap()["state"], "active");

    let files = || {
        let shared = [&bad, &good].map(|id| store_dir(&p.root).join(format!("{id}.json")));
        shared.map(|path| (fs::read(&path).unwrap(), fs::read(local_path(&path)).unwrap()))
    };
    let before = files();
    let e = tasks::strategy_api(&p.root, "DELETE", &["features", fid], json!({})).unwrap_err().1.0;
    assert!(e.contains("can't be read"), "{e}");
    assert_eq!(files(), before);
    assert!(tasks::record(&p.root, "features", fid).is_some());
}

#[test]
fn splitting_an_old_task_leaves_a_damaged_local_file() {
    let root = testing::Scratch::new();
    let local = testing::damage_local_file(&root, "t1");
    let path = store_dir(&root).join("t1.json");
    let combined = json!({"id":"t1","title":"Old","column":"backlog","home":".","notes":[{"text":"private"}]}).to_string();
    fs::write(&path, &combined).unwrap();
    let e = tasks::store::split_legacy(&root).unwrap_err().0;
    assert!(e.contains("can't be read"), "{e}");
    assert_eq!(fs::read_to_string(&path).unwrap(), combined);
    assert_eq!(fs::read_to_string(&local).unwrap(), "{");
}

