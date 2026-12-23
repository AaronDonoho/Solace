//! System reviews (D-265): a review run of the whole project for the review
//! kinds the human chose, its findings filed as Planning tasks under the
//! findings feature, and the log, one `SYSTEMREVIEWS.md` at a board's top
//! folder recording each completed review. Agents read the log; only Solace
//! writes it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::board::task_model::{Column, set_links};
use crate::failure::{Failure, Out, usage};
use crate::fsx;
#[cfg(test)]
#[path = "system_reviews_tests.rs"]
mod tests;
pub(crate) const FILE: &str = "SYSTEMREVIEWS.md";

const HEADER: &str = concat!(
    "# System reviews\n\n",
    "Each completed review of the whole project: its review kinds, the date, the version reviewed ",
    "and the tasks its findings created.\n\n",
);

/// The log's path at the board's top folder.
pub fn file(top: &Path) -> PathBuf {
    top.join(FILE)
}

/// Creates the log with its header when the board has none; an existing log is kept.
pub(crate) fn ensure(top: &Path) -> Result<(), crate::Failure> {
    let p = file(top);
    if p.exists() {
        return Ok(());
    }
    fs::create_dir_all(top)?;
    fsx::write_atomic(&p, HEADER)?;
    Ok(())
}

/// Adds one review's entry after everything the log already holds.
pub(crate) fn append(top: &Path, entry: &str) -> Result<(), crate::Failure> {
    ensure(top)?;
    let mut text = fs::read_to_string(file(top))?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if !text.is_empty() && !text.ends_with("\n\n") {
        text.push('\n');
    }
    text += entry.trim_end();
    text.push('\n');
    fsx::write_atomic(&file(top), text.as_bytes())?;
    Ok(())
}

/// The refusal of any agent command that would change the log.
pub(crate) fn refusal<T>(name: &str) -> Result<T, crate::Failure> {
    crate::lockdown::error("E6002", name, "only Solace writes this file: it adds an entry when a system review completes. `read` it")
}

/// The kinds a system review covers: the id a request names, and the name an
/// entry and a brief show.
pub(crate) const KINDS: [(&str, &str); 5] = [
    ("security", "Security"),
    ("code-quality", "Code quality"),
    ("user-experience", "User experience"),
    (ERROR_LOGS, "Error Logs"),
    (USAGE, "Usage"),
];

const FINDINGS_FORMAT: &str = "E7001 `review findings` takes the findings in `text` as a JSON list, `[]` for none";

const FINDINGS_TITLE: &str = "System review findings";

const FINDINGS_BODY: &str =
    "What system reviews found in the project, one task per finding. `SYSTEMREVIEWS.md` lists each review and its tasks.";

/// A review kind's name, when `id` names one.
fn kind_name(id: &str) -> Option<&'static str> {
    KINDS.iter().find(|(kind, _)| *kind == id).map(|(_, name)| *name)
}

/// The names of `kinds`, in order.
fn kind_names(kinds: &[String]) -> String {
    kinds.iter().filter_map(|k| kind_name(k)).collect::<Vec<_>>().join(", ")
}

/// The review kinds a start request names, each once; none, or one that
/// `top` doesn't offer, is refused.
pub(crate) fn requested_kinds(top: &Path, body: &Value) -> Result<Vec<String>, Failure> {
    let offered = offered(top);
    let known = offered.join(", ");
    let Some(list) = body["kinds"].as_array().filter(|list| !list.is_empty()) else {
        return Err(Failure(format!("E7001 a system review needs `kinds`, a list of one or more of: {known}"), 1));
    };
    let mut kinds: Vec<String> = vec![];
    for k in list {
        if *k == *USAGE && !offered.contains(&USAGE) {
            return Err(Failure(
                "E7001 this project doesn't offer a Usage review; `review = true` under `[usage]` in the top folder's solace.toml turns it on"
                    .into(),
                1,
            ));
        }
        let Some(id) = k.as_str().filter(|id| offered.contains(id)) else {
            return Err(Failure(format!("E7001 {k} is not a review kind; the kinds are: {known}"), 1));
        };
        if !kinds.iter().any(|x| x == id) {
            kinds.push(id.to_string());
        }
    }
    Ok(kinds)
}

/// Starts a system review of the kinds `body` names, its agent on its own thread.
pub(crate) fn start(top: &Path, body: &Value) -> Result<Value, Failure> {
    let run = begin(top, &requested_kinds(top, body)?)?;
    crate::board::runs::start_system_review(top.to_path_buf(), run["id"].as_str().unwrap_or("").to_string());
    Ok(run)
}

/// Records a system review run of `kinds` with the version it reviews; its
/// agent is launched apart. Refused while another review is open.
pub(crate) fn begin(top: &Path, kinds: &[String]) -> Result<Value, Failure> {
    let _starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if is_running(top) {
        return Err(Failure(ALREADY_RUNNING.into(), 1));
    }
    let context = json!({"kind": "project", "kinds": kinds, "version": reviewed_version(top)});
    let message = format!("Review the whole project for: {}.", kind_names(kinds));
    let mut run = crate::tasks::strategy::workspace_run(top, crate::tasks::strategy::SYSTEM_REVIEW_FAMILY, context, &message)?;
    run["read"] = json!(false);
    let (root, new) = (top.to_path_buf(), run.clone());
    crate::tasks::server::op(top, move || crate::tasks::strategy::put_run(&root, &new))?;
    Ok(run)
}

/// The version the workspace's manifests hold, every one of them when they differ.
fn reviewed_version(top: &Path) -> Option<String> {
    let found = crate::versions::json(top).ok()?;
    let mut versions: Vec<String> = vec![];
    for v in found["versions"].as_array()?.iter().filter_map(|v| v["version"].as_str()) {
        if !versions.iter().any(|x| x == v) {
            versions.push(v.to_string());
        }
    }
    (!versions.is_empty()).then(|| versions.join(", "))
}

/// The review kinds of run `run`.
fn run_kinds(run: &Value) -> Vec<String> {
    run["context"]["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

/// A system review run's prompt: its kinds, the projects to read, and how to report.
pub(crate) fn brief(top: &Path, run: &Value, _involvement: &str, _detail: &str, _asking: &str) -> String {
    let kinds = run_kinds(run);
    let projects = crate::workspace::members(top).unwrap_or_default().join(", ");
    let has = |kind: &str| kinds.iter().any(|k| k == kind);
    let of_code: Vec<String> = kinds.iter().filter(|k| ![ERROR_LOGS, USAGE].contains(&k.as_str())).cloned().collect();
    let reads = concat!(
        "with `view`, `inspect`, `refs`, `find`, `grep`, `files` and `read` ",
        "(`--project <folder>` for a project below the root), and `read DECISIONS.md` for what the human decided. ",
    );
    let mut work = if of_code.is_empty() {
        format!("Read the code of the projects ({projects}) {reads}\n")
    } else {
        format!(
            concat!(
                "Read every project ({projects}) {reads}",
                "Report the real problems of these kinds ({names}) in the project as it is now, each one work that a single task can do. ",
                "{ask}\n",
            ),
            projects = projects,
            reads = reads,
            names = kind_names(&of_code),
            ask = crate::board::briefs::FINDINGS_ASK,
        )
    };
    if has(ERROR_LOGS) {
        work += crate::log_review::INSTRUCTIONS;
    }
    if has(USAGE) {
        work += crate::usage_review::INSTRUCTIONS;
    }
    format!(
        concat!(
            "You are running a system review of the whole project for: {names}. ",
            "You work only through the Solace tool: there is no shell and no file access, and this run changes no code.\n",
            "{work}",
            "Finish with `review findings`, alone in its call, the findings in `text` as a JSON list of one object per finding: ",
            "`kind` (one of {ids}), `title` (the work in a few words), `body` (Markdown) and, when you know them, ",
            "`scope` (the project folders it changes). Send `[]` when there are none. ",
            "Each finding becomes a task in Planning, and the run ends.\n"
        ),
        names = kind_names(&kinds),
        work = work,
        ids = kinds.join(", "),
    )
}

/// A `review` command in system review run `rid`, which its guard let act:
/// `review findings` checks the findings here, then the task server files
/// them; `review log` and `review usage` are the reads of an Error Logs and a
/// Usage review, and `review tasks` of both.
pub(crate) fn command(top: &Path, rid: &str, a: &[&str], input: &mut dyn FnMut() -> Out, budget: usize) -> Out {
    let Some(run) = crate::tasks::strategy::strategy_run(top, rid) else {
        return Err(Failure(format!("E7023 unknown system review run {rid}"), 1));
    };
    let kinds = run_kinds(&run);
    let covers = |readers: &[&str]| kinds.iter().any(|k| readers.contains(&k.as_str()));
    let too_little = match a {
        ["review", "log", ..] if covers(&[ERROR_LOGS]) => return crate::log_review::command(top, &a[1..], budget),
        ["review", "tasks", ..] if covers(&[ERROR_LOGS, USAGE]) => return crate::log_review::command(top, &a[1..], budget),
        ["review", "usage", rest @ ..] if covers(&[USAGE]) => return crate::usage_review::command(rest, budget),
        ["review", "log", ..] => return crate::lockdown::error("E7010", "review log", "only an Error Logs review reads the error log"),
        ["review", "tasks", ..] => {
            return crate::lockdown::error("E7010", "review tasks", "only an Error Logs or a Usage review reads the task lists");
        }
        ["review", "usage", ..] => return crate::lockdown::error("E7010", "review usage", "only a Usage review reads the usage record"),
        ["review", "findings"] => false,
        ["review", "findings", "--too-little-use"] if covers(&[USAGE]) => true,
        _ => {
            return usage("review findings [--too-little-use], with the findings as a JSON list in `text`; the option is a Usage review's");
        }
    };
    let findings: Value = serde_json::from_str(&input()?).map_err(|_| Failure(FINDINGS_FORMAT.into(), 1))?;
    finding_tasks(top, &run, &findings)?;
    if too_little && findings.as_array().into_iter().flatten().any(|f| f["kind"] == USAGE) {
        return Err(Failure(
            "E7001 `--too-little-use` says there is too little to judge, so no finding can be of the kind usage".into(),
            1,
        ));
    }
    let recorded = if too_little { Some(crate::usage_review::amount()?) } else { None };
    crate::tasks::deliver(top, json!({"kind": "system_review_findings", "run": rid, "findings": findings, "tooLittleUse": recorded}))?;
    let run = crate::tasks::strategy::strategy_run(top, rid).unwrap_or(Value::Null);
    if run["state"] != "ended" {
        return Ok(format!("{}\n", crate::tasks::QUEUED));
    }
    let filed = &run["findings"];
    let ids: Vec<String> = filed.as_array().into_iter().flatten().filter_map(Value::as_str).map(|id| format!("task:{id}")).collect();
    Ok(match ids.len() {
        0 => "No findings were filed. The review is logged in SYSTEMREVIEWS.md, and the run has ended.\n".to_string(),
        n => format!(
            "Filed {n} findings in Planning: {}. The review is logged in SYSTEMREVIEWS.md, and the run has ended.\n",
            ids.join(", ")
        ),
    })
}

/// The Planning tasks review run `run`'s findings make, checked and not yet
/// written: each finding is of one of the run's kinds, with a title and a body.
fn finding_tasks(top: &Path, run: &Value, findings: &Value) -> Result<Vec<Value>, Failure> {
    let Some(findings) = findings.as_array() else { return Err(Failure(FINDINGS_FORMAT.into(), 1)) };
    let kinds = run_kinds(run);
    let rid = run["id"].as_str().unwrap_or("");
    let mut tasks = vec![];
    for (i, f) in findings.iter().enumerate() {
        let n = i + 1;
        let Some(kind) = f["kind"].as_str().filter(|k| kinds.iter().any(|x| x == k)) else {
            return Err(Failure(format!("E7001 finding {n}: `kind` must be one of this review's kinds: {}", kinds.join(", ")), 1));
        };
        if !f["body"].as_str().is_some_and(|b| !b.trim().is_empty()) {
            return Err(Failure(format!("E7001 finding {n}: `body` is required"), 1));
        }
        let mut fields = json!({"title": f["title"], "body": f["body"]});
        if let Some(scope) = f.get("scope") {
            fields["scope"] = scope.clone();
        }
        let origin = format!("Found by the {} review of system review run {rid}", kind_name(kind).unwrap_or(kind).to_lowercase());
        let mut t = crate::tasks::strategy::proposed_task(top, &origin, &fields, Column::Planning)
            .map_err(|e| Failure(format!("{} (finding {n})", e.0), e.1))?;
        t["rank"] = json!(t["rank"].as_f64().unwrap_or(0.) + i as f64);
        tasks.push(t);
    }
    Ok(tasks)
}

/// Files review run `rid`'s findings as Planning tasks under the findings
/// feature, all or none, logs the review (D-265 point 3), with how much use was
/// recorded when a Usage review had too little to judge (`too_little_use`),
/// then ends the run.
/// The task server applies it; a run that has ended was logged already, and
/// a run whose findings were filed but not logged keeps them and is only logged.
pub(crate) fn finish(top: &Path, rid: &str, findings: &Value, too_little_use: &Value) -> Result<(), Failure> {
    let Some(mut run) = crate::tasks::strategy::strategy_run(top, rid) else {
        return Err(Failure(format!("E7023 unknown system review run {rid}"), 1));
    };
    if run["state"] == "ended" {
        return Ok(());
    }
    if run["findings"].is_null() {
        run["findings"] = json!(file_findings(top, &run, findings)?);
        run["tooLittleUse"] = too_little_use.clone();
        crate::tasks::strategy::put_run(top, &run)?;
    }
    let ids: Vec<String> = run["findings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let logged =
        entry(&crate::decisions::today(), &run_kinds(&run), run["context"]["version"].as_str(), &ids, run["tooLittleUse"].as_str());
    append(top, &logged)?;
    crate::tasks::strategy::end_strategy(&mut run, "finished");
    crate::tasks::strategy::put_run(top, &run)
}

/// The standing findings feature: the one marked `findings` that is active or
/// complete, else a new active one. A feature in another state keeps its tasks
/// off the board (D-128 point 4), so it is not reused.
fn findings_feature(top: &Path) -> Result<Value, Failure> {
    let standing = crate::tasks::records(top, "features")
        .into_iter()
        .find(|f| f["findings"] == true && matches!(f["state"].as_str(), Some("active" | "complete")));
    if let Some(f) = standing {
        return Ok(f);
    }
    let new = json!({"title": FINDINGS_TITLE, "body": FINDINGS_BODY, "state": "active"});
    let mut f = crate::tasks::strategy_api(top, "POST", &["features"], new).map_err(|(_, e)| e)?;
    f["findings"] = json!(true);
    crate::tasks::store::put_record(top, "features", &f)?;
    Ok(f)
}

/// A review's entry in the log: its date and kinds, the version reviewed, the
/// tasks its findings made and, when a Usage review had too little to judge,
/// how much use was recorded.
fn entry(date: &str, kinds: &[String], version: Option<&str>, tasks: &[String], too_little_use: Option<&str>) -> String {
    let found =
        if tasks.is_empty() { "none".to_string() } else { tasks.iter().map(|t| format!("task:{t}")).collect::<Vec<_>>().join(", ") };
    let had = if kinds.len() == 1 { "Too little to judge" } else { "Usage had too little to judge" };
    let too_little = too_little_use.map_or(String::new(), |recorded| format!(". {had}: {recorded}."));
    format!("## {date}: {}\n\n- Version: {}\n- Findings: {found}{too_little}\n", kind_names(kinds), version.unwrap_or("none named"))
}

/// The log's text, for the System Review page to show. `GET /system-reviews/log`.
pub(crate) fn log(top: &Path) -> Result<Value, Failure> {
    Ok(json!({"text": fs::read_to_string(file(top))?}))
}

/// Writes run `run`'s findings as tasks under the findings feature, all or
/// none; the ids of the tasks written.
fn file_findings(top: &Path, run: &Value, findings: &Value) -> Result<Vec<String>, Failure> {
    let mut tasks = finding_tasks(top, run, findings)?;
    let batch = crate::tasks::store::batch(top)?;
    let written: Result<(), Failure> = (|| {
        if tasks.is_empty() {
            return Ok(());
        }
        let feature = findings_feature(top)?;
        for t in &mut tasks {
            set_links(top, t, &json!({"feature": feature["id"]}))?;
            crate::tasks::store::write(top, t)?;
        }
        Ok(())
    })();
    match written {
        Ok(()) => crate::tasks::store::batch_commit(batch)?,
        Err(e) => {
            crate::tasks::store::batch_rollback(batch);
            return Err(e);
        }
    }
    Ok(tasks.iter().filter_map(|t| t["id"].as_str().map(String::from)).collect())
}

/// The kind that reviews Solace's error log, not the project's code.
const ERROR_LOGS: &str = "error-logs";

/// Held while a review starts: the check for an open one and the new run's
/// record are one step, so two starts at once leave one run.
static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether a system review is open: only one runs at a time.
pub(crate) fn is_running(top: &Path) -> bool {
    crate::tasks::strategy::runs_list(top, crate::board::roles::SYSTEM_REVIEW_RUN).iter().any(|run| run["state"] != "ended")
}

/// Every system review, newest first: its run's state and outcome, when it
/// started and ended, its kinds, the version reviewed, its finding tasks,
/// whether the human has read it and, when it ended unfinished, the reason. A
/// run recorded without `read` counts as read. `GET /system-reviews`.
pub(crate) fn listed(top: &Path) -> Value {
    let mut reviews: Vec<Value> = crate::tasks::strategy::runs_list(top, crate::board::roles::SYSTEM_REVIEW_RUN)
        .into_iter()
        .map(|run| {
            json!({"id": run["id"], "state": run["state"], "outcome": run["outcome"], "reason": run["reason"],
                "started": run["started"], "ended": run["ended"], "kinds": run_kinds(&run),
                "version": run["context"]["version"], "findings": run["findings"].as_array().cloned().unwrap_or_default(),
                "read": run["read"] != false})
        })
        .collect();
    reviews.reverse();
    json!(reviews)
}

/// The refusal of a start while another review is open.
pub(crate) const ALREADY_RUNNING: &str = "E7003 a system review is already running; start another once it ends";

/// Marks every review that ended as read; answers with every review.
/// `POST /system-reviews/read`.
pub(crate) fn mark_read(top: &Path) -> Result<Value, Failure> {
    let unread = crate::tasks::strategy::runs_list(top, crate::board::roles::SYSTEM_REVIEW_RUN)
        .into_iter()
        .filter(|run| run["state"] == "ended" && run["read"] == false);
    for run in unread {
        crate::tasks::strategy::update_run(top, run["id"].as_str().unwrap_or(""), |run| {
            run["read"] = json!(true);
            Ok(())
        })?;
    }
    Ok(listed(top))
}

/// The kind that reviews how Solace is used, offered only where the settings turn it on (D-270).
const USAGE: &str = "usage";

/// The ids of the kinds `top` offers. `GET /system-reviews/kinds`.
pub(crate) fn offered(top: &Path) -> Vec<&'static str> {
    let usage = crate::usage_review::is_offered(top);
    KINDS.iter().map(|(kind, _)| *kind).filter(|kind| *kind != USAGE || usage).collect()
}
