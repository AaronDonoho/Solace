//! What the usage record (D-266 point 9) keeps of a completed task: the tokens
//! of all its runs and the lines it changed. A task is recorded once, when its
//! changes are measured and its last agent has exited.

use crate::Store;
use crate::board::reviews::{LAYOUT_RUN, OUTSIDE_RUN, before_of, changes_of, file_after, scope_stores, snapshot, text_of};
use crate::board::{run_usage, tokens};
use crate::failure::Failure;
use crate::{jsonx, lockdown, recipe, scope, tasks, usage};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;



/// Dependency locks that don't end in `.lock`.
const LOCKFILES: [&str; 4] = ["package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "go.sum"];

/// Marks `t`, which just completed with its changes kept, to be recorded.
pub(crate) fn completed(t: &mut Value) {
    if t["completion"].is_null() {
        t["completion"] = json!({"recorded": false});
    }
}

pub(crate) fn unrecorded(t: &Value) -> bool {
    t["completion"]["recorded"] == false
}

/// Measures what the completed task `t` changed, while its undo records are
/// still there, and records it unless an agent of it has yet to exit. `s` is
/// its home's store; none for a task with no project.
pub(crate) fn measure(root: &Path, s: Option<&Store>, t: &Value) {
    if !unrecorded(t) {
        return;
    }
    let measured = if t["completion"].get("lines").is_some() {
        None
    } else {
        let found = catch_unwind(AssertUnwindSafe(|| match s {
            Some(s) => Ok((lines(s, t)?, runs_elsewhere(s, t)?)),
            None => Ok::<_, Failure>((json!({"added": 0, "removed": 0}), false)),
        }));
        Some(found.ok().and_then(Result::ok).unwrap_or_default())
    };
    change(root, t["id"].as_str().unwrap_or(""), move |t| {
        if let Some((lines, elsewhere)) = measured {
            t["completion"]["lines"] = lines;
            t["completion"]["runsElsewhere"] = json!(elsewhere);
        }
    });
}

/// Keeps what run `rid`, whose last agent has exited, took.
pub(crate) fn run_counted(root: &Path, tid: &str, rid: &str, took: Value) {
    let rid = rid.to_string();
    change(root, tid, move |t| {
        let run = t["runs"].as_array_mut().into_iter().flatten().find(|r| r["id"] == rid.as_str());
        if let Some(run) = run.and_then(Value::as_object_mut) {
            run.remove("counting");
            run.insert("took".into(), took);
        }
    });
}

/// Changes task `tid` with `f`, and records it when nothing is left to count.
fn change(root: &Path, tid: &str, f: impl FnOnce(&mut Value) + Send + 'static) {
    let ready = tasks::update(root, tid, move |t| {
        f(t);
        let counting = t["runs"].as_array().into_iter().flatten().any(|r| r["counting"] == true);
        if !unrecorded(t) || t["completion"].get("lines").is_none() || counting {
            return Ok(None);
        }
        let entry = entry(t);
        t["completion"] = json!({"recorded": true});
        Ok(Some(entry))
    });
    if let Ok(Some(entry)) = ready {
        usage::record(&scope::top(root), entry);
    }
}

/// The usage record's entry for the measured task `t`. Its runs are grouped by
/// all that sets their tokens apart, so the work can be compared by its model.
fn entry(t: &Value) -> Value {
    let mut groups: Vec<(Value, Vec<Value>)> = vec![];
    for run in t["runs"].as_array().into_iter().flatten() {
        let took = if run["took"].is_object() { run["took"].clone() } else { run_usage::uncounted(run) };
        let group = json!({"kind": run_usage::kind(run), "model": took["model"], "effort": run["effort"], "version": took["version"]});
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, used)) => used.push(took["tokens"].clone()),
            None => groups.push((group, vec![took["tokens"].clone()])),
        }
    }
    let elsewhere = (t["completion"]["runsElsewhere"] == true).then_some(&Value::Null);
    let total = tokens::sum(groups.iter().flat_map(|(_, used)| used).chain(elsewhere));
    let runs: Vec<Value> = groups
        .into_iter()
        .map(|(mut group, used)| {
            group["count"] = json!(used.len());
            group["tokens"] = tokens::sum(used.iter());
            group
        })
        .collect();
    json!({"event": "task", "tokens": total, "runs": runs, "lines": t["completion"]["lines"]})
}

/// Whether a run this computer doesn't hold, one of another person's, changed code for `t`.
fn runs_elsewhere(s: &Store, t: &Value) -> Result<bool, Failure> {
    let here: HashSet<&str> = t["runs"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_str()).collect();
    for (_, st) in scope_stores(s, t)? {
        let mut q = st.db.prepare("SELECT DISTINCT run FROM board_touches WHERE task=?1 AND run IS NOT NULL")?;
        for run in q.query_map([t["id"].as_str()], |r| r.get::<_, String>(0))? {
            let run = run?;
            if ![LAYOUT_RUN, OUTSIDE_RUN].contains(&run.as_str()) && !here.contains(run.as_str()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The lines `t` added and removed over its projects.
fn lines(s: &Store, t: &Value) -> Result<Value, Failure> {
    let tid = t["id"].as_str().unwrap_or("");
    let stores = scope_stores(s, t)?;
    // What a stopped run left half-written becomes the task's own change first.
    for (_, st) in &stores {
        lockdown::recover(&st.root, st, &[])?;
    }
    let changes = changes_of(s, t)?;
    let mut texts: HashMap<String, (String, String)> = HashMap::new();
    for (dir, st) in &stores {
        let before: HashMap<String, Value> = before_of(st, tid)?.into_iter().collect();
        let now = snapshot(st)?;
        let settings = lockdown::settings(&st.root)?;
        let built = built_files(&scope::top(&s.root), dir);
        for c in changes.iter().filter(|c| c["project"] == *dir) {
            let key = c["entity"].as_str().unwrap_or("");
            let old = before.get(key).ok_or_else(|| Failure("the state before the task is gone".into(), 1))?;
            let (old, new) = match key.strip_prefix("file:") {
                Some(name) => {
                    let sides = [old.as_array().map(|b| jsonx::bytes(b)), file_after(&st.root, tid, name)];
                    let unwatched = |bytes: &Vec<u8>| lockdown::tier(&st.root, &settings, name, Some(bytes)).starts_with("unwatched");
                    if is_lockfile(name) || built.contains(name) || sides.iter().flatten().any(unwatched) {
                        continue;
                    }
                    let [old, new] = sides.map(|b| String::from_utf8_lossy(&b.unwrap_or_default()).into_owned());
                    (old, new)
                }
                None => (text_of(key, old).unwrap_or_default(), text_of(key, &now[key]).unwrap_or_default()),
            };
            // A symbol keeps its key in the project it moves to, so its two sides meet there.
            let place = if key.starts_with("symbol:") { key.to_string() } else { format!("{dir} {key}") };
            let (before, after) = texts.entry(place).or_default();
            for (text, side) in [(before, old), (after, new)] {
                text.push_str(&side);
                text.push('\n');
            }
        }
    }
    let counts = texts.values().map(|(old, new)| changed(old, new));
    let (added, removed) = counts.fold((0, 0), |(a, r), (added, removed)| (a + added, r + removed));
    Ok(json!({"added": added, "removed": removed}))
}

/// How many lines only `new` has, and how many only `old` has. A line that
/// moved within the text is in both, and a blank one isn't counted. Time and
/// memory grow with the text alone.
fn changed(old: &str, new: &str) -> (u64, u64) {
    let mut extra: HashMap<&str, i64> = HashMap::new();
    for line in new.lines().filter(|l| !l.is_empty()) {
        *extra.entry(line).or_default() += 1;
    }
    for line in old.lines().filter(|l| !l.is_empty()) {
        *extra.entry(line).or_default() -= 1;
    }
    extra
        .values()
        .fold((0, 0), |(added, removed), n| if *n > 0 { (added + n.unsigned_abs(), removed) } else { (added, removed + n.unsigned_abs()) })
}

fn is_lockfile(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.ends_with(".lock") || LOCKFILES.contains(&file)
}

/// The files project `dir`'s build writes: its outputs and their fingerprints.
fn built_files(top: &Path, dir: &str) -> HashSet<String> {
    let outputs = recipe::of(top, dir).ok().flatten().map(|r| recipe::resolved(top, &r)).unwrap_or_default();
    outputs.into_iter().flat_map(|o| [recipe::fingerprint_name(&o), o]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::reviews::record;
    use crate::board::runs::run_agents;
    use crate::board::task_model::{open, recover_project, split, task};
    use crate::board::tests::DONE_IS_FINAL;
    use crate::board::{server::api, tokens::agent_ended};
    use crate::error_log::with_log;
    use crate::testing::{Scratch, inbox_file};
    use std::fs;

    /// A workspace of two projects with a task in Planning over both.
    struct Work {
        root: Scratch,
        web: Store,
        parts: Store,
        tid: String,
    }

    impl Work {
        fn new() -> Work {
            let root = Scratch::new().with(&[
                ("solace.toml", "projects = [\"zebra\", \"parts\"]\n"),
                ("zebra/gleam.toml", "name = \"zebra\"\nversion = \"1.0.0\"\n"),
                ("zebra/src/app.gleam", "pub fn f() -> Int {\n  0\n}\n"),
                ("zebra/solace.toml", "[build]\noutputs = [\"priv/app.js\"]\nsteps = [{ name = \"a\", run = [\"true\"] }]\n"),
                ("parts/gleam.toml", "name = \"parts\"\nversion = \"1.0.0\"\n"),
                ("parts/src/lib.gleam", "pub fn z() -> Int {\n  0\n}\n"),
            ]);
            let [web, parts] = ["zebra", "parts"].map(|d| {
                crate::import(&root.join(d)).unwrap();
                open(&root.join(d)).unwrap()
            });
            let mut t = api(&web.root, "POST", "/tasks", json!({"title": "Quokka"})).unwrap();
            t["scope"] = json!(["zebra", "parts"]);
            t["column"] = json!("planning");
            tasks::put(&web, &t).unwrap();
            Work { root, web, parts, tid: t["id"].as_str().unwrap().to_string() }
        }

        fn task(&self) -> Value {
            task(&self.web.root, &self.tid).unwrap()
        }

        fn has(&self, runs: Value) {
            let mut t = self.task();
            t["runs"] = runs;
            tasks::put(&self.web, &t).unwrap();
        }

        /// A run that ended while its agent, which wrote `usage`, still has to exit.
        fn exiting(&self, id: &str, kind: &str, usage: Option<[u64; 4]>) -> Value {
            let log = self.root.join(format!("{id}.jsonl"));
            if let Some([input, read, write, output]) = usage {
                let usage = json!({"input_tokens": input, "cache_read_input_tokens": read, "cache_creation_input_tokens": write,
                    "output_tokens": output});
                fs::write(&log, format!("{}\n", json!({"type": "result", "usage": usage}))).unwrap();
                agent_ended(&log, "claude", None, false);
            }
            json!({"id": id, "kind": kind, "effort": "high", "state": "ended", "outcome": "finished", "log": log, "counting": true})
        }

        fn agent_exits(&self, rid: &str, model: &str) {
            run_agents(&self.web.root, &self.task(), rid, &json!({"id": "label", "agent": "claude", "model": model}));
        }

        /// Run `r1` changes one line in one project and adds three in the other.
        fn changes_code(&self) {
            for (s, name, module, text) in [
                (&self.web, Some("app.f"), None, "pub fn f() -> Int {\n  1\n}"),
                (&self.parts, None, Some("lib"), "pub fn y() -> Int {\n  2\n}"),
            ] {
                let before = snapshot(s).unwrap();
                s.submit_symbols(name, module, text).unwrap();
                record(s, &self.tid, "r1", &before, &snapshot(s).unwrap(), None).unwrap();
            }
        }

        fn acts(&self, action: &str) {
            api(&self.web.root, "POST", &format!("/tasks/{}/actions", self.tid), json!({"action": action})).unwrap();
        }

        fn logged<T>(&self, f: impl FnOnce() -> T) -> T {
            with_log(&self.root.join("log"), f)
        }

        /// The entries of completed tasks.
        fn entries(&self) -> Vec<Value> {
            self.logged(usage::recorded).into_iter().filter(|e| e["event"] == "task").collect()
        }
    }

    fn counts(v: &Value) -> Value {
        json!([v["input"], v["cacheRead"], v["cacheWrite"], v["output"], v["reported"]])
    }

    #[test]
    fn a_completed_task_is_recorded_with_all_its_runs_and_lines() {
        let w = Work::new();
        let mut failed = w.exiting("r2", "work", Some([20, 200, 2, 4]));
        failed["failed"] = json!(true);
        w.has(json!([
            w.exiting("r0", "investigate", Some([10, 100, 1, 3])),
            w.exiting("r1", "work", Some([30, 300, 3, 5])),
            failed,
            w.exiting("r3", "review", Some([40, 400, 4, 6])),
        ]));
        w.changes_code();
        w.logged(|| {
            for (rid, model) in [("r0", "opus"), ("r1", "opus"), ("r2", "opus"), ("r3", "haiku")] {
                w.agent_exits(rid, model);
            }
            w.acts("complete");
        });
        let entries = w.entries();
        assert_eq!(entries.len(), 1, "{entries:?}");
        let e = &entries[0];
        assert_eq!(counts(&e["tokens"]), json!([100, 1000, 10, 18, "complete"]));
        assert_eq!(e["lines"], json!({"added": 4, "removed": 1}));
        let runs: Vec<_> = e["runs"].as_array().unwrap().iter().map(|r| json!([r["kind"], r["model"], r["effort"], r["count"]])).collect();
        assert_eq!(
            runs,
            [json!(["investigate", "opus", "high", 1]), json!(["work", "opus", "high", 2]), json!(["review", "haiku", "high", 1])]
        );
        assert_eq!(counts(&e["runs"][1]["tokens"]), json!([50, 500, 5, 9, "complete"]));
        assert_eq!(e["runs"][1]["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn a_run_of_unknown_tokens_keeps_the_total_from_being_complete() {
        for (known, said) in [(true, "partial"), (false, "unknown")] {
            let w = Work::new();
            let old = json!({"id": "r1", "kind": "work", "state": "ended", "outcome": "finished"});
            w.has(json!([old, w.exiting("r2", "work", known.then_some([10, 0, 0, 1]))]));
            w.logged(|| {
                w.agent_exits("r2", "opus");
                w.acts("complete");
            });
            let e = &w.entries()[0];
            assert_eq!(e["tokens"]["reported"], said);
            assert_eq!((&e["runs"][0]["version"], &e["runs"][0]["tokens"]["reported"]), (&Value::Null, &json!("unknown")));
            assert_eq!(e["lines"], json!({"added": 0, "removed": 0}));
        }
    }

    #[test]
    fn a_change_by_a_run_of_another_computer_leaves_the_total_unknown() {
        let w = Work::new();
        w.changes_code();
        w.logged(|| w.acts("complete"));
        assert_eq!((&w.entries()[0]["tokens"]["reported"], &w.entries()[0]["runs"]), (&json!("unknown"), &json!([])));
    }

    #[test]
    fn a_canceled_task_is_recorded_only_if_it_is_completed_later() {
        let w = Work::new();
        w.has(json!([w.exiting("r1", "work", Some([10, 0, 0, 1]))]));
        w.changes_code();
        w.logged(|| {
            w.agent_exits("r1", "opus");
            w.acts("cancel");
        });
        assert_eq!(w.entries(), [Value::Null; 0]);
        w.logged(|| {
            w.acts("to_planning");
            w.acts("complete");
        });
        let entries = w.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!((counts(&entries[0]["tokens"]), &entries[0]["lines"]["added"]), (json!([10, 0, 0, 1, "complete"]), &json!(0)));
    }

    #[test]
    fn runs_on_two_versions_models_and_efforts_stay_apart() {
        let w = Work::new();
        let run = |id: &str, model: &str, effort: &str, version: &str, input: u64| {
            json!({"id": id, "kind": "work", "effort": effort, "state": "ended", "took": {"model": model, "version": version,
                "tokens": {"input": input, "cacheRead": 0, "cacheWrite": 0, "output": 1, "reported": "complete"}}})
        };
        w.has(json!([
            run("r1", "opus", "high", "0.2.9", 1),
            run("r2", "opus", "high", "0.2.12", 2),
            run("r3", "haiku", "high", "0.2.12", 4),
            run("r4", "haiku", "low", "0.2.12", 8),
        ]));
        w.logged(|| w.acts("complete"));
        let e = &w.entries()[0];
        let runs: Vec<_> =
            e["runs"].as_array().unwrap().iter().map(|r| json!([r["model"], r["effort"], r["version"], r["tokens"]["input"]])).collect();
        let wanted = [
            json!(["opus", "high", "0.2.9", 1]),
            json!(["opus", "high", "0.2.12", 2]),
            json!(["haiku", "high", "0.2.12", 4]),
            json!(["haiku", "low", "0.2.12", 8]),
        ];
        assert_eq!(runs, wanted);
        assert_eq!(e["tokens"]["input"], 15);
    }

    #[test]
    fn a_task_completed_while_its_agent_exits_waits_for_its_tokens() {
        let w = Work::new();
        w.has(json!([w.exiting("r1", "review", Some([10, 0, 0, 1]))]));
        w.changes_code();
        w.logged(|| w.acts("complete"));
        assert_eq!(w.entries(), [Value::Null; 0]);
        w.logged(|| {
            w.agent_exits("r1", "opus");
            settle_again(&w);
        });
        let entries = w.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!((counts(&entries[0]["tokens"]), &entries[0]["lines"]["added"]), (json!([10, 0, 0, 1, "complete"]), &json!(4)));
    }

    fn settle_again(w: &Work) {
        crate::board::reviews::settle_final(&w.root, &w.tid).unwrap();
    }

    #[test]
    fn a_restart_while_an_agent_exits_leaves_one_entry() {
        let w = Work::new();
        w.has(json!([w.exiting("r1", "work", None)]));
        w.changes_code();
        w.logged(|| {
            w.acts("complete");
            for _ in 0..2 {
                recover_project(&w.web.root, false, None).unwrap();
                crate::board::reviews::resettle(&w.root);
            }
        });
        let entries = w.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!((&entries[0]["tokens"]["reported"], &entries[0]["lines"]["added"]), (&json!("unknown"), &json!(4)));
    }

    /// A completion the last server never settled is measured by the next one.
    #[test]
    fn a_task_left_unsettled_without_changes_is_recorded_by_resettle() {
        let w = Work::new();
        let mut t = w.task();
        t["column"] = json!("complete");
        tasks::put(&w.web, &t).unwrap();
        w.logged(|| crate::board::reviews::resettle(&w.root));
        assert_eq!(w.entries(), [Value::Null; 0], "a task completed before it was marked");
        completed(&mut t);
        tasks::put(&w.web, &t).unwrap();
        w.logged(|| crate::board::reviews::resettle(&w.root));
        let e = &w.entries()[0];
        assert_eq!((counts(&e["tokens"]), &e["runs"]), (json!([0, 0, 0, 0, "complete"]), &json!([])));
    }

    #[test]
    fn an_agents_done_completes_a_task_and_solace_closing_one_does_not() {
        for (message, entries) in
            [(json!({"kind": "agent", "command": "done", "run": "r1", "text": "Done"}), 1), (json!({"kind": "close"}), 0)]
        {
            let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n"), ("solace.toml", DONE_IS_FINAL)]);
            let mut t = api(&p.root, "POST", "/tasks", json!({"title": "Shapes"})).unwrap();
            let tid = t["id"].as_str().unwrap().to_string();
            t["column"] = json!("todo");
            t["runs"] = json!([{"id": "r1", "kind": "work", "state": if entries == 1 { "running" } else { "ended" }}]);
            tasks::put(&p, &t).unwrap();
            let mut message = message;
            message["task"] = json!(tid);
            inbox_file(&p.root, "0001", message);
            let recorded = with_log(&p.root.join("log"), || {
                tasks::drain(&p.root);
                usage::recorded()
            });
            assert_eq!(task(&p.root, &tid).unwrap()["column"], "done");
            assert_eq!(recorded.iter().filter(|e| e["event"] == "task").count(), entries);
        }
    }

    #[test]
    fn files_a_tool_writes_add_no_lines() {
        let w = Work::new();
        w.has(json!([{"id": "r1", "kind": "work", "state": "ended"}]));
        fs::write(w.web.root.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::create_dir_all(w.web.root.join("priv")).unwrap();
        let names = ["bun.lock", "package-lock.json", "priv/app.js", "priv/app.js.fingerprint", "ignored.txt", "narwhal.md"];
        let (mut before, mut after) = (json!({}), json!({}));
        for name in names {
            fs::write(w.web.root.join(name), "one\ntwo\n").unwrap();
            before[format!("file:{name}")] = Value::Null;
            after[format!("file:{name}")] = json!(b"one\ntwo\n");
        }
        let big = "x\n".repeat(200_000);
        before["file:gone.js"] = json!(big.as_bytes());
        after["file:gone.js"] = Value::Null;
        record(&w.web, &w.tid, "r1", &before, &after, None).unwrap();
        w.logged(|| w.acts("complete"));
        assert_eq!(w.entries()[0]["lines"], json!({"added": 2, "removed": 0}));
    }

    #[test]
    fn a_symbol_moved_to_another_project_adds_no_lines() {
        let w = Work::new();
        w.has(json!([{"id": "r1", "kind": "work", "state": "ended"}]));
        let now = snapshot(&w.parts).unwrap();
        let (key, row) = now.as_object().unwrap().iter().find(|(k, _)| k.starts_with("symbol:")).unwrap();
        let with = json!({ key: row });
        record(&w.web, &w.tid, "r1", &with, &json!({}), None).unwrap();
        record(&w.parts, &w.tid, "r1", &json!({}), &with, None).unwrap();
        w.logged(|| w.acts("complete"));
        assert_eq!(w.entries()[0]["lines"], json!({"added": 0, "removed": 0}));
    }

    #[test]
    fn a_large_rewritten_text_is_counted() {
        let text = |word: &str| (0..100_000).map(|n| format!("{word}{n}\n")).collect::<String>();
        assert_eq!(changed(&text("a"), &format!("{}same\n", text("b"))), (100_001, 100_000));
        assert_eq!(changed("a\nb\n\nb\n", "b\na\nc\n"), (1, 1));
    }

    #[test]
    fn no_name_of_the_work_reaches_the_record_and_no_tokens_reach_git() {
        let w = Work::new();
        w.has(json!([w.exiting("r1", "work", Some([10, 0, 0, 1])), w.exiting("r2", "work", None)]));
        w.changes_code();
        fs::write(w.web.root.join("narwhal.md"), "one\n").unwrap();
        record(&w.web, &w.tid, "r1", &json!({"file:narwhal.md": null}), &json!({"file:narwhal.md": b"one\n"}), None).unwrap();
        w.logged(|| {
            w.agent_exits("r1", "C:/Users/wombat/x.gguf");
            assert!(w.task()["runs"][0]["took"].is_object());
            assert!(!split(&w.task()).0.to_string().contains("took"));
            w.agent_exits("r2", "/home/wombat/x.gguf");
            w.acts("complete");
        });
        let all = w.logged(usage::recorded);
        assert_eq!(all.last().unwrap()["runs"][0]["model"], "x.gguf");
        let text = json!(all).to_string();
        for word in ["zebra", "Quokka", "narwhal", "wombat", "label", "r1", &w.tid] {
            assert!(!text.contains(word), "{word}: {text}");
        }
    }

    #[test]
    fn a_record_that_cannot_be_written_leaves_completing_as_it_was() {
        let w = Work::new();
        w.has(json!([{"id": "r1", "kind": "work", "state": "ended"}]));
        w.changes_code();
        fs::create_dir_all(w.root.join("log")).unwrap();
        fs::write(w.root.join("log/usage"), "a file, not a folder").unwrap();
        w.logged(|| w.acts("complete"));
        let t = w.task();
        assert_eq!((&t["column"], &t["settleFailed"]), (&json!("complete"), &Value::Null));
        assert!(before_of(&w.web, &w.tid).unwrap().is_empty() && before_of(&w.parts, &w.tid).unwrap().is_empty());
    }
}
