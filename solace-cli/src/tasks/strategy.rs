use serde_json::Value;
use serde_json::json;
use std::path::Path;
use std::path::PathBuf;
use std::fs;
use crate::now;
use crate::sha256;
use crate::unique_id;
use crate::failure::Failure;
use crate::tasks::server::op;
use crate::tasks::store::records;
use crate::tasks::store::record;
use crate::tasks::store::mark_start;
use crate::tasks::store::put_record;
use crate::tasks::store::remove_record;
use crate::tasks::store::log;
use crate::tasks::store::write;
use crate::tasks::store::write_tasks_then;
use crate::tasks::store::write_features;
use crate::tasks::store::recover;
use crate::board;
use crate::fsx;
use crate::jsonx;
use crate::board::task_model::Column;
use crate::workspace;
use crate::scope;
use crate::board::task_model::task_root;
use crate::board::task_model::all_tasks;
use crate::board::task_model::conversation;
use crate::board::task_model::note;
use crate::board::task_model::end_run;
use crate::board::task_model::plan_for_feature;
use crate::board::task_model::set_links;
use crate::board::task_model::change;
use crate::board::runs::transcript;
use crate::board::task_model::created;
use crate::board::setup::system;
use crate::board::setup::chosen_model;
use crate::board::roles::STRATEGY_RUN;
/// Moves task `t` from Backlog to Planning when its feature is `active`
/// (D-134), as `board::plan_for_feature` says. Whether it moved.
pub(crate) fn plan(top: &Path, t: &mut Value) -> bool {
    let Some(f) = t["feature"].as_str().and_then(|id| record(top, "features", id)) else { return false };
    plan_for_feature(top, t, &f)
}

/// The states of a milestone or a feature (D-87 point 8; `upcoming` was
/// `planned` before D-128).
const STATES: [&str; 5] = ["proposed", "upcoming", "active", "complete", "canceled"];

pub(crate) fn strategy_dir(top: &Path, kind: &str) -> PathBuf {
    top.join(".solace/strategy").join(kind)
}

/// The event key of one record of `kind` (`milestones` or `features`).
pub(crate) fn singular(kind: &str) -> &'static str {
    if kind == "milestones" { "milestone" } else { "feature" }
}

pub(crate) fn rank_of(v: &Value) -> f64 {
    v["rank"].as_f64().unwrap_or(0.)
}

/// The rank a new record takes at the end of its group: all milestones, or the
/// features of one milestone (or of none), leaving out `except`.
fn end_rank(top: &Path, kind: &str, milestone: &Value, except: &str) -> f64 {
    let group = |r: &&Value| r["id"] != except && (kind == "milestones" || r["milestone"] == *milestone);
    records(top, kind).iter().filter(group).map(rank_of).fold(0., f64::max) + 1.
}

/// `/milestones...` and `/features...` (D-87), root records: reads take nothing
/// and a change is one operation. An error comes with its HTTP status: 404 for an
/// unknown id in the path, 400 for one in the body, else 409.
pub fn strategy_api(top: &Path, method: &str, parts: &[&str], body: Value) -> Result<Value, (u16, Failure)> {
    recover(top).map_err(|e| (409, e))?;
    if method == "GET" && parts.len() == 1 {
        return Ok(json!(records(top, parts[0])));
    }
    let (root, method) = (top.to_path_buf(), method.to_string());
    let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
    let done = op(top, move || {
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let mut status = 409;
        Ok(strategy(&root, &method, &parts, &body, &mut status).map_err(|e| (status, e)))
    })
    .map_err(|e| (409, e))?;
    done
}

fn strategy(top: &Path, method: &str, parts: &[&str], req: &Value, status: &mut u16) -> Result<Value, Failure> {
    let kind = parts[0];
    match (method, parts.len()) {
        ("POST", 1) => create_record(top, kind, req, status),
        ("PATCH", 2) => edit_record(top, kind, parts[1], req, status),
        ("DELETE", 2) => delete_record(top, kind, parts[1], status),
        _ => board::err("E7001", "unknown route"),
    }
}

fn unknown_id<T>(kind: &str, id: &str, status: &mut u16, code: u16) -> Result<T, Failure> {
    *status = code;
    board::err("E7023", format!("unknown {} {id}", singular(kind)))
}

/// Checks the type of each field a request names.
fn check_fields(kind: &str, req: &Value) -> Result<(), Failure> {
    let link = if kind == "milestones" { "targetDate" } else { "milestone" };
    for k in ["title", "body", "state", "rank", link] {
        let Some(x) = req.get(k) else { continue };
        let ok = match k {
            "title" => x.as_str().is_some_and(|t| !t.trim().is_empty()),
            "body" => x.is_string(),
            "state" => x.as_str().is_some_and(|s| STATES.contains(&s)),
            "rank" => x.is_number(),
            _ => x.is_string() || x.is_null(),
        };
        if !ok {
            return board::err("E7001", format!("invalid {k}"));
        }
    }
    Ok(())
}

/// The milestone a feature request names, which must exist (any state).
fn linked(top: &Path, req: &Value, status: &mut u16) -> Result<Value, Failure> {
    match req.get("milestone") {
        Some(Value::String(m)) if record(top, "milestones", m).is_none() => unknown_id("milestones", m, status, 400),
        Some(m) => Ok(m.clone()),
        None => Ok(Value::Null),
    }
}

fn create_record(top: &Path, kind: &str, req: &Value, status: &mut u16) -> Result<Value, Failure> {
    let (v, new) = composed(top, kind, req, status)?;
    if new {
        put_record(top, kind, &v)?;
    }
    Ok(v)
}

/// The record a `POST` of `req` creates, checked and not yet written, and
/// whether it is new: a `request` seen before gives its record.
fn composed(top: &Path, kind: &str, req: &Value, status: &mut u16) -> Result<(Value, bool), Failure> {
    check_fields(kind, req)?;
    let Some(title) = req["title"].as_str() else { return board::err("E7001", "title required") };
    let request = match req.get("request") {
        None => None,
        Some(Value::String(r)) if !r.is_empty() => Some(r.clone()),
        Some(_) => return board::err("E7001", "request must be a string"),
    };
    if let Some(r) = &request
        && let Some(v) = records(top, kind).into_iter().find(|v| v["request"] == *r)
    {
        return Ok((v, false));
    }
    let mut v = json!({"id": unique_id(), "title": title, "body": req["body"].as_str().unwrap_or(""),
        "state": req["state"].as_str().unwrap_or("proposed")});
    if kind == "milestones" {
        v["targetDate"] = req.get("targetDate").cloned().unwrap_or(Value::Null);
    } else {
        v["milestone"] = linked(top, req, status)?;
        v["startTime"] = Value::Null;
        v["colorSlot"] = Value::Null;
        mark_start(top, kind, &mut v);
    }
    v["rank"] = json!(end_rank(top, kind, &v["milestone"], ""));
    if let Some(r) = request {
        v["request"] = json!(r);
    }
    Ok((v, true))
}

fn edit_record(top: &Path, kind: &str, id: &str, req: &Value, status: &mut u16) -> Result<Value, Failure> {
    let v = edited(top, kind, id, req, status)?;
    put_record(top, kind, &v)?;
    Ok(v)
}

/// Record `id` as a `PATCH` of `req` leaves it, checked and not yet written.
fn edited(top: &Path, kind: &str, id: &str, req: &Value, status: &mut u16) -> Result<Value, Failure> {
    let Some(mut v) = record(top, kind, id) else { return unknown_id(kind, id, status, 404) };
    check_fields(kind, req)?;
    let link = if kind == "milestones" { "targetDate" } else { "milestone" };
    if kind == "features" {
        linked(top, req, status)?;
    }
    let moved = kind == "features" && req.get("milestone").is_some_and(|m| *m != v["milestone"]);
    for k in ["title", "body", "state", "rank", link] {
        if let Some(x) = req.get(k) {
            v[k] = x.clone();
        }
    }
    // A feature that changes milestone goes to the end of its new group, unless the request ranks it.
    if moved && req.get("rank").is_none() {
        v["rank"] = json!(end_rank(top, kind, &v["milestone"], id));
    }
    mark_start(top, kind, &mut v);
    Ok(v)
}

/// Deletes a record. Its features and tasks lose their link in the same batch,
/// so a failure or crash leaves no link to a missing record (D-87 point 5).
fn delete_record(top: &Path, kind: &str, id: &str, status: &mut u16) -> Result<Value, Failure> {
    recover(top)?;
    let Some(v) = record(top, kind, id) else { return unknown_id(kind, id, status, 404) };
    let mut tasks: Vec<Value>;
    let features: Vec<Value>;
    if kind == "milestones" {
        tasks = all_tasks(top)?.into_iter().filter(|t| t["milestone"] == id).collect();
        for t in &mut tasks {
            t["milestone"] = Value::Null;
        }
        features = records(top, "features")
            .into_iter()
            .filter(|f| f["milestone"] == id)
            .map(|mut f| {
                f["milestone"] = Value::Null;
                f
            })
            .collect();
    } else {
        let link = singular(kind);
        tasks = all_tasks(top)?.into_iter().filter(|t| t[link] == id).collect();
        for t in &mut tasks {
            t[link] = Value::Null;
        }
        features = Vec::new();
    }
    write_tasks_then(top, &tasks, None, || {
        write_features(top, &features)?;
        remove_record(top, kind, id)
    })?;
    Ok(v)
}

/// The most characters (Unicode scalar values) the vision may hold (D-92).
pub const VISION_LIMIT: usize = 1000;

/// The vision's file (D-91): internal, so agents can't reach it.
pub(crate) fn vision_file(top: &Path) -> PathBuf {
    top.join(".solace/strategy/vision.md")
}

/// The vision as it is, `{text, revision}`; none yet reads as "".
pub fn vision(top: &Path) -> Value {
    let text = fs::read_to_string(vision_file(top)).unwrap_or_default();
    json!({"text": text, "revision": format!("sha256:{}", sha256(text.as_bytes()))})
}

/// `/vision` (D-91), at the root only. `PUT {text, base}` writes only over the
/// revision the editor started from: another is `E7026` (409), and nothing is
/// written. A malformed body is 400, and so is text over `VISION_LIMIT`
/// characters (`E7027`, D-92).
pub fn vision_api(top: &Path, method: &str, body: Value) -> Result<Value, (u16, Failure)> {
    match method {
        "GET" => Ok(vision(top)),
        "PUT" => {
            let (Some(text), Some(base)) = (body["text"].as_str(), body["base"].as_str()) else {
                return board::err("E7001", "text and base must be strings").map_err(|e| (400, e));
            };
            within_limit(text).map_err(|e| (400, e))?;
            let (root, text, base) = (top.to_path_buf(), text.to_string(), base.to_string());
            op(top, move || {
                if vision(&root)["revision"] != base.as_str() {
                    return Ok(Err((409, Failure("E7026 the vision changed since this edit began; reload it".into(), 1))));
                }
                Ok(Ok(write_vision(&root, &text)?))
            })
            .map_err(|e| (409, e))?
        }
        _ => board::err("E7001", "unknown route").map_err(|e| (409, e)),
    }
}

/// Refuses vision text over `VISION_LIMIT` characters (`E7027`, D-92).
fn within_limit(text: &str) -> Result<(), Failure> {
    let count = text.chars().count();
    if count > VISION_LIMIT {
        return board::err("E7027", format!("the vision is {count} characters; the limit is {VISION_LIMIT}"));
    }
    Ok(())
}

/// Writes the vision and logs it as a root event, inside the caller's operation.
fn write_vision(top: &Path, text: &str) -> Result<Value, Failure> {
    fsx::replace_bytes(vision_file(top).parent().unwrap(), "vision.md", text.as_bytes())?;
    let v = vision(top);
    log(top, "", &json!({"vision": v}));
    Ok(v)
}

/// Every strategy run (D-93), oldest first, without its notes: the list
/// `GET /strategy/runs` returns and a new connection's replay sends.
pub fn strategy_runs(top: &Path) -> Vec<Value> {
    runs_list(top, STRATEGY_RUN)
}

/// Writes a workspace run and logs it in full as a root event: no project. A
/// system review logs the whole list of reviews instead.
pub(crate) fn put_run(top: &Path, run: &Value) -> Result<(), Failure> {
    let kind = run["kind"].as_str().unwrap_or(STRATEGY_RUN);
    jsonx::replace_pretty(&run_dir(top, kind), &format!("{}.json", run["id"].as_str().unwrap_or("")), run)?;
    let event = match kind {
        crate::board::roles::DESIGN_RUN => json!({"designRun": run}),
        crate::board::roles::NOTES_RUN => return Ok(()),
        crate::board::roles::SYSTEM_REVIEW_RUN => json!({"systemReviews": crate::system_reviews::listed(top)}),
        _ => json!({"strategyRun": run}),
    };
    log(top, "", &event);
    Ok(())
}

/// One workspace run as its file holds it, strategy or design, if there is one.
pub(crate) fn strategy_run(top: &Path, rid: &str) -> Option<Value> {
    read_run(top, rid, "run").ok()
}

/// Changes strategy run `rid` with `f`, read and written as one operation.
pub(crate) fn update_run<R: Send + 'static>(
    top: &Path,
    rid: &str,
    f: impl FnOnce(&mut Value) -> Result<R, Failure> + Send + 'static,
) -> Result<R, Failure> {
    let (root, rid) = (top.to_path_buf(), rid.to_string());
    op(top, move || {
        let mut run = read_run(&root, &rid, "run")?;
        let out = f(&mut run)?;
        put_run(&root, &run)?;
        Ok(out)
    })
}

/// Ends strategy run `run` with `outcome`: its notes become one transcript
/// note, as a discussion's do.
pub(crate) fn end_strategy(run: &mut Value, outcome: &str) {
    let (model, rid) = (run["model"].as_str().unwrap_or("").to_string(), run["id"].as_str().unwrap_or("").to_string());
    end_run(run, outcome);
    let turns = run["notes"].as_array_mut().map(std::mem::take).unwrap_or_default();
    if !turns.is_empty() {
        note(run, "solace", Some(&rid), &conversation(&turns, &model));
    }
}

/// `/strategy/runs...` (D-93), at the root only; `parts` are those after `runs`.
/// Reads take nothing and a change is one operation. Starting a run records it;
/// its agent is launched elsewhere, and stops when it sees the run ended. An
/// error comes with its HTTP status: 404 for an unknown id in the path, 400 for
/// a malformed body, else 409.
pub fn strategy_runs_api(top: &Path, method: &str, parts: &[&str], body: Value) -> Result<Value, (u16, Failure)> {
    runs_api(top, method, parts, body, system)
}

/// The system settings, with the models a run may choose: `board::system`, or
/// a stand-in in tests.
type System = fn() -> Result<Value, Failure>;

pub(crate) fn runs_api(top: &Path, method: &str, parts: &[&str], body: Value, system: System) -> Result<Value, (u16, Failure)> {
    family_runs_api(top, method, parts, body, system, STRATEGY_FAMILY)
}

fn change_run(
    top: &Path,
    method: &str,
    parts: &[&str],
    req: &Value,
    system: System,
    family: Family,
    status: &mut u16,
) -> Result<Value, Failure> {
    if method == "POST" && parts.is_empty() {
        return start_run(top, req, system, family, status);
    }
    let rid = parts.first().copied().unwrap_or("");
    let mut run = known_run(family.kind, rid, find_run_record(top, family.kind, rid)).map_err(|(code, e)| {
        *status = code;
        e
    })?;
    let origin = run_origin(top, &run);
    let open = run["state"] != "ended";
    match (method, &parts[1..]) {
        ("POST", ["notes"]) => {
            let Some(text) = req["text"].as_str().filter(|t| !t.trim().is_empty()) else {
                *status = 400;
                return board::err("E7001", "a note needs text");
            };
            if !open {
                return board::err("E7003", format!("the {} run has ended", family.kind));
            }
            let designs = message_notes(top, req, family, status)?;
            message_note(&mut run, rid, text, designs);
            crate::board::run_log::message_received(None, Some(rid), "message");
            crate::board::run_usage::message_sent(top, family.kind, &run["notes"], Some(rid));
        }
        // An approved proposal is applied in this same operation (D-93), and every
        // answer to one is noted on the run.
        ("POST", ["questions", qid]) => {
            let Some(q) = run["questions"].as_array_mut().and_then(|qs| qs.iter_mut().find(|q| q["id"] == *qid)) else {
                *status = 404;
                return board::err("E7023", format!("unknown question {qid}"));
            };
            let Some(answer) = req.get("text").or_else(|| req.get("option")).and_then(Value::as_str) else {
                *status = 400;
                return board::err("E7001", "answer required");
            };
            let chosen = req.get("text").is_none();
            if chosen && !q["options"].as_array().is_some_and(|o| o.contains(&json!(answer))) {
                *status = 400;
                return board::err("E7001", "option is not offered");
            }
            if !q["answer"].is_null() {
                return board::err("E7003", "the question is already answered");
            }
            if !open {
                return board::err("E7003", format!("the {} run has ended", family.kind));
            }
            let mut answer = answer.to_string();
            if q["proposal"]["kind"] == "design" {
                answer = if chosen && answer == "Approve" {
                    apply_design_proposal(top, rid, &q["proposal"]).unwrap_or_else(|e| format!("Not applied: {}", e.0))
                } else if chosen {
                    "Rejected; the design was not changed".into()
                } else {
                    format!("Not applied; the human answered: {answer}")
                };
            } else if !q["proposal"].is_null() {
                if chosen && matches!(answer.as_str(), "Approve" | "Approve to Planning") {
                    let column = if answer == "Approve to Planning" { Column::Planning } else { Column::First };
                    answer = apply_proposal(top, rid, &origin, &q["proposal"], column).unwrap_or_else(|e| format!("Not applied: {}", e.0));
                } else if !chosen {
                    answer = format!("Not applied; the human answered: {answer}");
                }
            }
            q["answer"] = json!(answer);
            let facts = crate::error_log::run_facts(None, &json!({"id": rid, "kind": family.kind}));
            crate::decisions::log_not_applied(
                "tasks::strategy.change_run",
                facts,
                q["proposal"]["kind"].as_str().unwrap_or(family.kind),
                &answer,
            );
            crate::board::run_log::message_received(None, Some(rid), "answer");
            crate::board::run_usage::answered(top, q, chosen);
            if !q["proposal"].is_null() {
                let what = q["text"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string();
                note(&mut run, "solace", Some(rid), &format!("Proposal: {what}\n\nAnswer: {answer}"));
            }
        }
        ("POST", ["end"]) => {
            if !open {
                return board::err("E7003", format!("the {} run has ended", family.kind));
            }
            end_strategy(&mut run, "planned");
        }
        _ => return board::err("E7001", "unknown route"),
    }
    put_run(top, &run)?;
    Ok(run)
}

/// Starts a workspace run: its first message is its first note. One open run per
/// context; a strategy context names the page, or a feature or milestone that
/// exists. A design run is always the whole Design page (D-240). A task context
/// is refused: a workspace run is never started on a task (D-202).
fn start_run(top: &Path, req: &Value, system: System, family: Family, status: &mut u16) -> Result<Value, Failure> {
    *status = 400;
    let Some(text) = req["text"].as_str().filter(|t| !t.trim().is_empty()) else {
        return board::err("E7001", format!("a {} run starts with a message", family.kind));
    };
    let c = &req["context"];
    let context = if family.kind == crate::board::roles::DESIGN_RUN {
        match c["kind"].as_str() {
            None | Some("page") => json!({"kind": "page"}),
            _ => return board::err("E7001", "a design run is about the whole Design page, not a task, feature or milestone"),
        }
    } else {
        match (c["kind"].as_str(), c["id"].as_str()) {
            (Some("page"), _) => json!({"kind": "page"}),
            (Some("task"), _) => return board::err("E7001", "a strategy run starts on the page, not a task"),
            (Some(kind @ ("feature" | "milestone")), Some(id)) => {
                if record(top, &format!("{kind}s"), id).is_none() {
                    return board::err("E7023", format!("unknown {kind} {id}"));
                }
                json!({"kind": kind, "id": id})
            }
            _ => return board::err("E7001", "context must be {kind: page} or {kind: task|feature|milestone, id}"),
        }
    };
    let m = family_model(&system()?, req, family).map_err(|e| {
        if e.0.starts_with("E7011") {
            *status = 409;
        }
        e
    })?;
    *status = 409;
    if let Some(open) = run_records(top, family.kind).iter().find(|r| r["state"] != "ended" && on_page(&r["context"]) == context) {
        return board::err("E7003", format!("{} run {} on this context is open", family.kind, open["id"].as_str().unwrap_or("")));
    }
    let designs = message_notes(top, req, family, status)?;
    let mut run = new_run(top, family, &m, context);
    let id = run["id"].as_str().unwrap_or("").to_string();
    message_note(&mut run, &id, text, designs);
    put_run(top, &run)?;
    crate::board::run_usage::message_sent(top, family.kind, &run["notes"], Some(&id));
    Ok(run)
}

/// What an approved strategy proposal (D-93) writes, built as its request
/// would be and checked before anything is written.
enum Built {
    /// A feature or milestone (`kind` "features" or "milestones"), and whether it is new.
    Record(&'static str, Value, bool),
    /// A task, and whether it is new.
    Task(Value, bool),
    Vision(String),
}

/// Builds proposal `p` of strategy run `rid` against the records as they are
/// now, writing nothing: a feature or milestone as `POST`/`PATCH` would, a task
/// as `POST /tasks` or its `PATCH` would (with a `solace` note naming the run),
/// or the vision's new text. A new task goes in `column`.
fn build(top: &Path, rid: &str, p: &Value, column: Column) -> Result<Built, Failure> {
    let (fields, id) = (&p["fields"], p["id"].as_str());
    let mut status = 409;
    match p["kind"].as_str().unwrap_or("") {
        kind @ ("feature" | "milestone") => {
            let plural = if kind == "feature" { "features" } else { "milestones" };
            Ok(match id {
                Some(id) => Built::Record(plural, edited(top, plural, id, fields, &mut status)?, false),
                None => {
                    let (v, new) = composed(top, plural, fields, &mut status)?;
                    Built::Record(plural, v, new)
                }
            })
        }
        "task" => match id {
            Some(id) => {
                let Some(t) = all_tasks(top)?.into_iter().find(|t| t["id"] == id) else {
                    return board::err("E7023", format!("unknown task {id}"));
                };
                let home = task_root(top, &t);
                let (mut t, _) = change(&home, id, "PATCH", &[], fields)?;
                note(&mut t, "solace", None, &format!("Changed by strategy run {rid}"));
                Ok(Built::Task(t, false))
            }
            None => Ok(Built::Task(proposed_task(top, &format!("Created by strategy run {rid}"), fields, column)?, true)),
        },
        "vision" => {
            let Some(text) = fields["text"].as_str() else { return board::err("E7001", "a vision proposal needs its text") };
            within_limit(text)?;
            Ok(Built::Vision(text.to_string()))
        }
        _ => board::err("E7001", "a proposal is for a task, feature, milestone or the vision"),
    }
}

/// The task a strategy proposal creates: `POST /tasks` in the first project of
/// its `scope` (the root's own without one), in `column` (Planning is its
/// first column if it has none, D-132), with `feature`, `milestone` and
/// `dependsOn` set as `PATCH` sets them. Every folder in `scope` must be a
/// project (D-129): a proposal naming one that isn't is refused here, when the
/// proposal is sent, before the human is asked. `origin`, a `solace` note,
/// says what proposed it.
pub(crate) fn proposed_task(top: &Path, origin: &str, fields: &Value, column: Column) -> Result<Value, Failure> {
    let folders: Vec<String> = match fields.get("scope") {
        None => vec![".".into()],
        Some(v) => {
            let ok = |d: &str| !d.is_empty() && !d.starts_with('/') && !d.split('/').any(|p| p == "..");
            let named: Option<Vec<String>> =
                v.as_array().map(|a| a.iter().filter_map(Value::as_str).filter(|d| ok(d)).map(String::from).collect());
            match named {
                Some(n) if !n.is_empty() && n.len() == v.as_array().unwrap().len() => n,
                _ => return board::err("E7001", "scope must be a list of project folders below the root"),
            }
        }
    };
    let members = workspace::members(top)?;
    if let Some(d) = folders.iter().find(|d| !members.contains(d)) {
        return board::err("E7001", format!("{d} is not a project; scope takes project folders: {}", members.join(", ")));
    }
    let mut body = fields.clone();
    body["scope"] = json!(folders);
    let mut t = created(&scope::path(top, &folders[0]), &body, column)?;
    note(&mut t, "solace", None, origin);
    set_links(top, &mut t, fields)?;
    Ok(t)
}

/// Id `id` without its link prefix: an agent copies `task:<id>` from a reply (D-148)
/// where a plain id is asked for.
pub(crate) fn bare_id(id: &str) -> &str {
    ["task:", "feature:", "milestone:"].iter().find_map(|p| id.strip_prefix(p)).unwrap_or(id)
}

/// A proposal's fields with each linked id bare: `feature`, `milestone` and `dependsOn`.
pub(crate) fn bare_links(mut fields: Value) -> Value {
    for k in ["feature", "milestone"] {
        if let Some(id) = fields[k].as_str() {
            fields[k] = json!(bare_id(id));
        }
    }
    if let Some(deps) = fields.get_mut("dependsOn").and_then(Value::as_array_mut) {
        for d in deps.iter_mut() {
            if let Some(id) = d.as_str() {
                *d = json!(bare_id(id));
            }
        }
    }
    fields
}

/// A strategy run's proposal (D-93) as the question its agent waits on:
/// checked as its request would be, writing nothing. `fields` is the JSON
/// object of the request, or for the vision its new text. The question names
/// the `complete` or `canceled` feature and milestone a task proposal links to,
/// which Approve also sets `upcoming`.
pub(crate) fn proposal(top: &Path, rid: &str, kind: &str, id: Option<&str>, text: &str) -> Result<Value, Failure> {
    if kind == "decision" {
        let entry = crate::decisions::entry(text)?;
        let base = entry.edit.map(|n| crate::decisions::current(top, n)).transpose()?;
        let what = match (entry.edit, &base) {
            (Some(n), Some(current)) => {
                format!("Change decision D-{n}\n\nCurrent:\n{current}\n\nProposed:\n## D-{n} {}\n{}", entry.title, entry.body)
            }
            _ => format!("Record decision \"{}\"\n\n{}", entry.title, entry.body),
        };
        let mut p = json!({"kind": "decision", "fields": {"title": entry.title, "body": entry.body}, "edit": entry.edit, "base": base});
        if let (Some(n), Some(current)) = (entry.edit, &base) {
            let (title, body) = crate::decisions::wording(current);
            p["id"] = json!(format!("D-{n}"));
            p["before"] = json!({"title": title, "body": body});
        }
        return Ok(json!({"id": unique_id(), "text": what, "options": ["Approve", "Reject"], "proposal": p, "answer": null}));
    }
    let id = id.map(bare_id);
    let fields = if kind == "vision" { json!({"text": text}) } else { proposal_fields(kind, id.is_some(), text)? };
    let offers_planning = kind == "task" && id.is_none() && matches!(fields.get("feature"), None | Some(Value::Null));
    let mut p = json!({"kind": kind, "fields": fields});
    // D-115: the record's current value of each proposed field, as the human
    // sees only what changes. The vision's is its text.
    let current = match (kind, id) {
        ("vision", _) => Some(vision(top)),
        (_, Some(id)) => match kind {
            "task" => all_tasks(top)?.into_iter().find(|t| t["id"] == id),
            k => record(top, &format!("{k}s"), id),
        },
        (_, None) => None,
    };
    if let Some(id) = id {
        p["id"] = json!(id);
    }
    if let Some(r) = &current {
        let mut before = serde_json::Map::new();
        for k in p["fields"].as_object().into_iter().flat_map(|o| o.keys()) {
            before.insert(k.clone(), r.get(k).cloned().unwrap_or(Value::Null));
        }
        p["before"] = Value::Object(before);
    }
    if kind == "vision" {
        p["base"] = vision(top)["revision"].clone();
    }
    let built = build(top, rid, &p, Column::First)?;
    let mut reopens = vec![];
    let mut says = String::new();
    if let Built::Task(t, _) = &built {
        let milestone = if fields.get("milestone").is_some() || fields.get("feature").is_some() { &t["milestone"] } else { &Value::Null };
        for (kind, id) in [("feature", &fields["feature"]), ("milestone", milestone)] {
            let Some(r) = id.as_str().and_then(|id| record(top, &format!("{kind}s"), id)) else { continue };
            if matches!(r["state"].as_str(), Some("complete" | "canceled")) {
                says += &format!(
                    "\n\nApproving also sets the {kind} {} (\"{}\", now {}) back to upcoming.",
                    r["id"].as_str().unwrap_or(""),
                    r["title"].as_str().unwrap_or(""),
                    r["state"].as_str().unwrap_or("")
                );
                reopens.push(json!({"kind": kind, "id": r["id"]}));
            }
        }
    }
    if !reopens.is_empty() {
        p["reopens"] = json!(reopens);
    }
    let proposed = fields["title"].as_str();
    let current_title = current.as_ref().filter(|_| id.is_some()).and_then(|r| r["title"].as_str());
    let title = match (current_title, proposed) {
        (Some(old), Some(new)) if old != new => format!(" \"{old}\" → \"{new}\""),
        (Some(old), _) => format!(" \"{old}\""),
        (None, Some(new)) => format!(" \"{new}\""),
        (None, None) => String::new(),
    };
    let what = match (kind, id) {
        ("vision", _) => format!("Replace the vision\n\n{text}"),
        (_, Some(id)) => format!("Change {kind} {id}{title}\n\n```json\n{}\n```", serde_json::to_string_pretty(&fields).unwrap()),
        (_, None) => format!("Create {kind}{title}\n\n```json\n{}\n```", serde_json::to_string_pretty(&fields).unwrap()),
    };
    let options = if offers_planning { json!(["Approve", "Approve to Planning", "Reject"]) } else { json!(["Approve", "Reject"]) };
    Ok(json!({"id": unique_id(), "text": format!("{what}{says}"), "options": options, "proposal": p, "answer": null}))
}

/// Applies strategy run `rid`'s approved proposal `p` as its request would be
/// applied (D-93), with the same refusals. Everything is built and checked
/// first, the vision's base among it, so a refused apply writes nothing. The
/// answer to record: what was applied. A new task goes in `column`.
fn apply_proposal(top: &Path, rid: &str, origin: &str, p: &Value, column: Column) -> Result<String, Failure> {
    if p["kind"] == "decision" {
        let entry = crate::decisions::Entry {
            title: p["fields"]["title"].as_str().unwrap_or("").to_string(),
            body: p["fields"]["body"].as_str().unwrap_or("").to_string(),
            edit: p["edit"].as_u64().map(|n| n as u32),
        };
        let changed = entry.edit.is_some();
        let id = crate::decisions::append(top, &entry, "human", origin, p["base"].as_str())?;
        let what = if changed { "changed" } else { "added" };
        return Ok(format!("Approved and {what} {id}"));
    }
    if p["kind"] == "vision" && vision(top)["revision"] != p["base"] {
        return board::err("E7026", "the vision changed since the proposal; it was not replaced");
    }
    let built = build(top, rid, p, column)?;
    let mut status = 409;
    let mut reopened = vec![];
    for r in p["reopens"].as_array().into_iter().flatten() {
        let plural = if r["kind"] == "milestone" { "milestones" } else { "features" };
        reopened.push((plural, edited(top, plural, r["id"].as_str().unwrap_or(""), &json!({"state": "upcoming"}), &mut status)?));
    }
    // Set once all are checked, and before the task is written, so the task
    // never sees its feature reopen as `active` and is planned (D-134).
    for (plural, v) in reopened {
        put_record(top, plural, &v)?;
    }
    let answer = match built {
        Built::Record(plural, v, new) => {
            put_record(top, plural, &v)?;
            let created = format!(": created {}:{}", singular(plural), v["id"].as_str().unwrap_or(""));
            format!("Approved and applied{}", if new { created.as_str() } else { "" })
        }
        Built::Task(t, new) => {
            write(top, &t)?;
            let created = if new {
                format!(
                    ": created task:{}{}",
                    t["id"].as_str().unwrap_or(""),
                    if matches!(column, Column::Planning) { " (Planning)" } else { "" }
                )
            } else {
                String::new()
            };
            format!("Approved and applied{created}")
        }
        Built::Vision(text) => {
            write_vision(top, &text)?;
            "Approved and applied".into()
        }
    };
    Ok(answer)
}

/// `context` with a task read as the page (D-202).
fn on_page(context: &Value) -> Value {
    if context["kind"] == "task" { json!({"kind": "page"}) } else { context.clone() }
}

/// Plans every Backlog task whose feature is `active` (D-134), as one
/// operation of the task server: run when the server starts, so tasks stored
/// before the rule move without a click.
pub fn plan_active(top: &Path) -> Result<(), Failure> {
    let root = top.to_path_buf();
    op(top, move || {
        for mut t in all_tasks(&root)? {
            // One task that can't be saved must not keep the server from starting.
            if plan(&root, &mut t)
                && let Err(e) = write(&root, &t)
            {
                let message = format!("planning task {}", t["id"].as_str().unwrap_or(""));
                crate::error_log::error("tasks::strategy.plan_active", &message, Some(&e.0));
            }
        }
        Ok(())
    })
}

pub const PERSONA_LIMIT: usize = VISION_LIMIT;

pub(crate) const PERSONA_FIELDS: [(&str, &str); 4] =
    [("objectives", "Objectives"), ("tools", "Tools"), ("concerns", "Concerns"), ("other", "Other")];

/// The personas' file (D-216): internal, next to the vision.
pub(crate) fn personas_file(top: &Path) -> PathBuf {
    top.join(".solace/strategy/personas.json")
}

/// Every persona, in creation order.
pub fn personas(top: &Path) -> Vec<Value> {
    persona_store(top).map(|(list, _)| list).unwrap_or_default()
}

/// The personas and retired ids. A missing file is empty; a damaged one is a
/// failure, so a write never replaces it with an empty list (D-216).
fn persona_store(top: &Path) -> Result<(Vec<Value>, Vec<String>), Failure> {
    let path = personas_file(top);
    if !path.exists() {
        return Ok((Vec::new(), Vec::new()));
    }
    let v = jsonx::read(&path).map_err(|_| persona_damaged())?;
    let Some(personas) = v["personas"].as_array() else { return Err(persona_damaged()) };
    let retired = match v.get("retired") {
        None => Vec::new(),
        Some(Value::Array(ids)) => {
            ids.iter().map(|id| id.as_str().map(str::to_string).ok_or_else(persona_damaged)).collect::<Result<_, _>>()?
        }
        Some(_) => return Err(persona_damaged()),
    };
    Ok((personas.clone(), retired))
}

fn save_personas(top: &Path, list: &[Value], retired: &[String]) -> Result<(), Failure> {
    let doc = json!({"personas": list, "retired": retired});
    fsx::replace_bytes(personas_file(top).parent().unwrap(), "personas.json", &serde_json::to_vec_pretty(&doc).unwrap())?;
    log(top, "", &json!({"personas": list}));
    Ok(())
}

fn fresh_persona_id(list: &[Value], retired: &[String]) -> String {
    loop {
        let id = unique_id();
        if !retired.contains(&id) && !list.iter().any(|p| p["id"] == id.as_str()) {
            return id;
        }
    }
}

fn persona_fields(body: &Value) -> Result<Value, Failure> {
    let Some(name) = body["name"].as_str() else { return board::err("E7001", "name must be a string") };
    let name = name.trim();
    if name.is_empty() {
        return board::err("E7001", "a persona needs a name");
    }
    let mut p = json!({"name": name});
    for (key, _) in PERSONA_FIELDS {
        let text = match body.get(key) {
            None => "",
            Some(Value::String(text)) => text.as_str(),
            Some(_) => return board::err("E7001", format!("{key} must be a string")),
        };
        p[key] = json!(text);
    }
    persona_within_limit(&p)?;
    Ok(p)
}

fn persona_revision(p: &Value) -> String {
    let text: Vec<&str> =
        std::iter::once("name").chain(PERSONA_FIELDS.iter().map(|(key, _)| *key)).map(|key| p[key].as_str().unwrap_or("")).collect();
    format!("sha256:{}", sha256(text.join("\u{0}")))
}

fn persona_within_limit(p: &Value) -> Result<(), Failure> {
    let count: usize = std::iter::once("name")
        .chain(PERSONA_FIELDS.iter().map(|(key, _)| *key))
        .map(|key| p[key].as_str().unwrap_or("").chars().count())
        .sum();
    if count > PERSONA_LIMIT {
        return board::err("E7029", format!("the persona is {count} characters; the limit is {PERSONA_LIMIT}"));
    }
    Ok(())
}

fn create_persona(top: &Path, body: &Value, status: &mut u16) -> Result<Value, Failure> {
    let mut p = persona_fields(body).map_err(|e| {
        *status = 400;
        e
    })?;
    let (mut list, retired) = persona_store(top).map_err(|e| {
        *status = 409;
        e
    })?;
    p["id"] = json!(fresh_persona_id(&list, &retired));
    p["revision"] = json!(persona_revision(&p));
    list.push(p.clone());
    save_personas(top, &list, &retired)?;
    Ok(p)
}

fn replace_persona(top: &Path, id: &str, body: &Value, status: &mut u16) -> Result<Value, Failure> {
    let (mut list, retired) = persona_store(top).map_err(|e| {
        *status = 409;
        e
    })?;
    let Some(i) = list.iter().position(|p| p["id"] == id) else {
        *status = 404;
        return board::err("E7023", format!("unknown persona {id}"));
    };
    let Some(base) = body["base"].as_str() else {
        *status = 400;
        return board::err("E7001", "base must be a string");
    };
    let mut p = persona_fields(body).map_err(|e| {
        *status = 400;
        e
    })?;
    if list[i]["revision"] != base {
        *status = 409;
        return board::err("E7028", "the persona changed since this edit began; reload it");
    }
    p["id"] = json!(id);
    p["revision"] = json!(persona_revision(&p));
    list[i] = p.clone();
    save_personas(top, &list, &retired)?;
    Ok(p)
}

fn delete_persona(top: &Path, id: &str, status: &mut u16) -> Result<Value, Failure> {
    let (mut list, mut retired) = persona_store(top).map_err(|e| {
        *status = 409;
        e
    })?;
    let Some(i) = list.iter().position(|p| p["id"] == id) else {
        *status = 404;
        return board::err("E7023", format!("unknown persona {id}"));
    };
    let removed = list.remove(i);
    retired.push(id.to_string());
    save_personas(top, &list, &retired)?;
    Ok(removed)
}

fn persona_change(top: &Path, method: &str, parts: &[&str], body: &Value, status: &mut u16) -> Result<Value, Failure> {
    match (method, parts.len()) {
        ("POST", 0) => create_persona(top, body, status),
        ("PUT", 1) => replace_persona(top, parts[0], body, status),
        ("DELETE", 1) => delete_persona(top, parts[0], status),
        _ => {
            *status = 400;
            board::err("E7001", "unknown route")
        }
    }
}

/// `/personas` (D-216), at the root only: the list, create, replace over one
/// persona's revision, and delete. A refusal writes nothing.
pub fn personas_api(top: &Path, method: &str, parts: &[&str], body: Value) -> Result<Value, (u16, Failure)> {
    if method == "GET" && parts.is_empty() {
        return Ok(json!(personas(top)));
    }
    let (root, method) = (top.to_path_buf(), method.to_string());
    let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
    let done = op(top, move || {
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let mut status = 409;
        Ok(persona_change(&root, &method, &parts, &body, &mut status).map_err(|e| (status, e)))
    })
    .map_err(|e| (409, e))?;
    done
}

fn persona_damaged() -> Failure {
    Failure("E7030 the personas file is unreadable; it was left as it is".into(), 1)
}

/// Which workspace runs a route serves (D-240): strategy runs (D-93) or design runs.
#[derive(Clone, Copy)]
pub(crate) struct Family {
    pub kind: &'static str,
    pub role: Option<&'static str>,
}

pub(crate) const STRATEGY_FAMILY: Family = Family { kind: STRATEGY_RUN, role: None };

pub(crate) const DESIGN_FAMILY: Family = Family { kind: crate::board::roles::DESIGN_RUN, role: Some("designer") };

/// Where `kind`'s workspace runs are kept: strategy runs beside the plan (D-93),
/// design runs in their own folder (D-240).
fn run_dir(top: &Path, kind: &str) -> PathBuf {
    if kind == crate::board::roles::DESIGN_RUN {
        top.join(".solace/design/runs")
    } else if kind == crate::board::roles::NOTES_RUN {
        top.join(".solace/release-notes")
    } else if kind == crate::board::roles::SYSTEM_REVIEW_RUN {
        top.join(".solace/system-reviews")
    } else {
        strategy_dir(top, "runs")
    }
}

/// One workspace run of `kind`, or `None` when it has no record. The error of
/// a record that can't be read says so.
fn run_record(top: &Path, kind: &str, rid: &str) -> Result<Option<Value>, Failure> {
    if !crate::board::task_model::valid_id(rid) {
        return Ok(None);
    }
    let path = run_dir(top, kind).join(format!("{rid}.json"));
    let run = jsonx::read_existing(&path).map_err(|e| Failure(format!("its record {} can't be read: {}", path.display(), e.0), e.1))?;
    Ok(run.map(|run| super::store::stored(kind, run, &path)))
}

/// Every workspace run file of `kind`, in no order; an unreadable one is skipped.
fn run_records(top: &Path, kind: &str) -> Vec<Value> {
    let mut out = vec![];
    let Ok(entries) = fs::read_dir(run_dir(top, kind)) else { return out };
    for p in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
        if let Some(v) = jsonx::read_opt(&p) {
            out.push(super::store::stored(kind, v, &p));
        }
    }
    out
}

/// Every workspace run of `kind`, oldest first, without its notes: the list a
/// `GET` returns and a new connection's replay sends. `startedNanos` orders the
/// runs of one second; a run recorded without it comes before those with it.
pub(crate) fn runs_list(top: &Path, kind: &str) -> Vec<Value> {
    let mut out = run_records(top, kind);
    for r in out.iter_mut().filter_map(Value::as_object_mut) {
        r.remove("notes");
        if r.get("state").and_then(Value::as_str) == Some("ended") {
            r.remove("questions");
        }
    }
    out.sort_by_cached_key(|r| (r["started"].as_u64(), r["startedNanos"].as_u64(), r["id"].as_str().map(String::from)));
    out
}

/// The model a run starts on: the request's, or the family role's default (D-240).
fn family_model(config: &Value, req: &Value, family: Family) -> Result<Value, Failure> {
    if req["model"].as_str().is_some() {
        return chosen_model(config, req);
    }
    let Some(role) = family.role else { return chosen_model(config, req) };
    let mut body = req.clone();
    body["model"] = config["role_models"][role]["default"].clone();
    chosen_model(config, &body)
}

/// A workspace run route (D-240): `family` picks the store and the run kind.
fn family_runs_api(top: &Path, method: &str, parts: &[&str], body: Value, system: System, family: Family) -> Result<Value, (u16, Failure)> {
    if (method, parts) == ("GET", &[]) {
        return Ok(json!(runs_list(top, family.kind)));
    }
    if let Some(rid) = parts.first() {
        // The task server's thread can't wait for a record to be readable, so the wait is here.
        let mut run = known_run(family.kind, rid, jsonx::retry_read(|| find_run_record(top, family.kind, rid)))?;
        if method == "GET" && parts.len() == 1 {
            run["transcript"] = json!(transcript(Path::new(run["log"].as_str().unwrap_or(""))));
            return Ok(run);
        }
    }
    let (root, method) = (top.to_path_buf(), method.to_string());
    let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
    op(top, move || {
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let mut status = 409;
        Ok(change_run(&root, &method, &parts, &body, system, family, &mut status).map_err(|e| (status, e)))
    })
    .map_err(|e| (409, e))?
}

/// `/design/runs...` over the family machinery, with the system config injected.
pub(crate) fn design_runs_with(top: &Path, method: &str, parts: &[&str], body: Value, system: System) -> Result<Value, (u16, Failure)> {
    family_runs_api(top, method, parts, body, system, DESIGN_FAMILY)
}

/// `/design/runs...` (D-240), at the root only; `parts` are those after `runs`.
pub fn design_runs_api(top: &Path, method: &str, parts: &[&str], body: Value) -> Result<Value, (u16, Failure)> {
    design_runs_with(top, method, parts, body, system)
}

/// Every design run (D-240), oldest first, without its notes.
pub fn design_runs(top: &Path) -> Vec<Value> {
    runs_list(top, crate::board::roles::DESIGN_RUN)
}

/// A design run's change (D-243): applied to a copy, checked, and saved at
/// once as a new version with the run as its source. `id` edits that design;
/// none creates one. A design the run has not read, or that gained a version
/// since the run read it, is refused with `E7026`.
pub(crate) fn design_proposal(top: &Path, rid: &str, id: Option<&str>, text: &str) -> Result<String, Failure> {
    let (request, operations) = design_request(text, id)?;
    let Some(run) = strategy_run(top, rid) else {
        return board::err("E7023", format!("unknown design run {rid}"));
    };
    let current_agent = || crate::board::runs::refuse_replaced_agent(&read_run_with_retry(top, rid, "design run")?);
    match id {
        Some(id) => {
            let (mut design, read) = design_to_change(top, &run, id)?;
            let given = apply_design_change(&mut design, &operations)?;
            let saved = crate::design::save_guarded(top, &design, crate::design::Source::DesignRun(rid), || {
                current_agent()?;
                if newest_design_version(top, id)? != read {
                    return board::err("E7026", format!("the design changed since you read it; read design {id} again and propose again"));
                }
                Ok(())
            })?;
            let reply = match saved {
                Some(number) => format!("Saved version {number}"),
                None => "Nothing changed; the design was already as proposed".into(),
            };
            Ok(with_given_ids(reply, &given))
        }
        None => {
            let id = unique_id();
            let mut design = new_design(&request, id.clone())?;
            let given = apply_design_change(&mut design, &operations)?;
            let saved = crate::design::save_guarded(top, &design, crate::design::Source::DesignRun(rid), current_agent)?;
            let reply = match saved {
                Some(number) => format!("Saved version {number}: created design:{id}"),
                None => format!("Saved: created design:{id}"),
            };
            Ok(with_given_ids(reply, &given))
        }
    }
}

/// Applies design run `rid`'s approved proposal `p` through the design save
/// path, with the run as the version's source, and answers what happened. A
/// design whose newest version differs from the proposal's base is refused, so
/// an accept never overwrites a change made after the proposal.
fn apply_design_proposal(top: &Path, rid: &str, p: &Value) -> Result<String, Failure> {
    let design = &p["design"];
    let id = design["id"].as_str().unwrap_or_default();
    let created = p.get("id").is_none();
    let proposed_at = p["created"].as_u64();
    let saved = crate::design::save_guarded(top, design, crate::design::Source::DesignRun(rid), || {
        if let Some(deleted_at) = crate::design::deleted_at(top, id) {
            let deleted_since = proposed_at.map_or(true, |at| deleted_at >= at);
            if created || deleted_since {
                return board::err("E7026", "the design was deleted since the proposal; propose it again");
            }
        }
        if created {
            if crate::design::deleted(top, id) || crate::design::show(top, id).is_ok() {
                return board::err("E7026", "a design now has that id; propose it again");
            }
            return Ok(());
        }
        let versions = crate::design::versions(top, id)?;
        let newest = versions.as_array().and_then(|v| v.first()).map(|v| v["number"].clone());
        let stale = if p["base"].is_null() { newest.is_some() } else { newest.as_ref() != Some(&p["base"]) };
        if stale {
            return board::err("E7026", "the design changed since the proposal; propose it again");
        }
        Ok(())
    })?;
    if !created && saved.is_none() {
        return Ok("Approved; the design was already as proposed".into());
    }
    let created = if created { format!(": created design:{id}") } else { String::new() };
    Ok(match saved {
        Some(number) => format!("Approved and saved version {number}{created}"),
        None => format!("Approved and saved{created}"),
    })
}

/// The design notes a message carries, resolved now; other run kinds ignore them (D-245).
fn message_notes(top: &Path, req: &Value, family: Family, status: &mut u16) -> Result<Vec<Value>, Failure> {
    if family.kind != crate::board::roles::DESIGN_RUN {
        return Ok(vec![]);
    }
    let Some(notes) = req.get("notes") else { return Ok(vec![]) };
    let Some(notes) = notes.as_array() else {
        *status = 400;
        return board::err("E7001", "notes must be a list");
    };
    notes
        .iter()
        .map(|note| {
            crate::design::resolve_note(top, note).map_err(|(code, failure)| {
                *status = code;
                failure
            })
        })
        .collect()
}

/// Records the human's message, with any notes pointing at design elements.
fn message_note(run: &mut Value, rid: &str, text: &str, designs: Vec<Value>) {
    note(run, "human", Some(rid), text);
    if !designs.is_empty()
        && let Some(last) = run["notes"].as_array_mut().and_then(|notes| notes.last_mut())
    {
        last["designNotes"] = Value::Array(designs);
    }
}

/// The newest saved version of `id`, or null when it has none.
fn newest_design_version(top: &Path, id: &str) -> Result<Value, Failure> {
    crate::design::newest_version(top, id)
}

/// Records that design run `rid` was shown design `id` at version `read`, so
/// a later change is refused if the design gained a version in between.
pub(crate) fn record_design_read(top: &Path, rid: &str, id: &str, read: &Value) -> Result<(), Failure> {
    let Some(run) = strategy_run(top, rid) else {
        return board::err("E7023", format!("unknown design run {rid}"));
    };
    if run["design_reads"].get(id) == Some(read) {
        return Ok(());
    }
    let session = crate::board::runs::agent_session();
    crate::tasks::deliver(top, json!({"kind": "design_read", "run": rid, "design": id, "version": read, "session": session}))
}

/// `/decisions`: the board's decision log, newest first.
pub fn decisions_api(top: &Path, method: &str, _body: Value) -> Result<Value, (u16, Failure)> {
    match method {
        "GET" => Ok(crate::decisions::api(top)),
        _ => Err((400, Failure("E7001 unknown route".into(), 1))),
    }
}

/// What a strategy run's decision attribution names: the page, or the feature
/// or milestone it was started on (D-255).
fn run_origin(top: &Path, run: &Value) -> String {
    let c = &run["context"];
    match c["kind"].as_str() {
        Some(kind @ ("feature" | "milestone")) => {
            let id = c["id"].as_str().unwrap_or("");
            let title = record(top, &format!("{kind}s"), id)
                .and_then(|r| r["title"].as_str().map(str::to_string))
                .unwrap_or_else(|| id.to_string());
            format!("strategy run on {kind} \"{title}\"")
        }
        _ => "strategy run on the Strategy page".into(),
    }
}

/// A design run's change checked without saving it: the same request, read
/// rule and refusal as `design propose`, with a short outline when it passes.
pub(crate) fn design_check(top: &Path, rid: &str, id: Option<&str>, text: &str) -> Result<String, Failure> {
    let (request, operations) = design_request(text, id)?;
    let Some(run) = strategy_run(top, rid) else {
        return board::err("E7023", format!("unknown design run {rid}"));
    };
    let before = match id {
        Some(id) => design_to_change(top, &run, id)?.0,
        // A check validates a new design without assigning or saving an id.
        None => new_design(&request, "0000000000000000".into())?,
    };
    let mut after = before.clone();
    let given = apply_design_change(&mut after, &operations)?;
    let outline = crate::design::outline(&before, &after, &operations);
    Ok(with_given_ids(outline, &given))
}

fn design_request(text: &str, id: Option<&str>) -> Result<(Value, Vec<Value>), Failure> {
    let request = match serde_json::from_str::<Value>(text) {
        Ok(value) if value.is_object() => value,
        _ => return board::err("E7001", "the proposal's operations go in `text`, as a JSON object"),
    };
    let operations = request
        .get("operations")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| Failure("E7001 a design proposal needs `operations` as a list: add, remove, move or set".into(), 1))?;
    let allowed: &[&str] = if id.is_some() { &["operations"] } else { &["title", "tab", "operations"] };
    if let Some(key) = request.as_object().into_iter().flat_map(|object| object.keys()).find(|key| !allowed.contains(&key.as_str())) {
        let edit = if id.is_some() { " that edits" } else { "" };
        return board::err("E7001", format!("a design proposal{edit} takes {}; not `{key}`", allowed.join(", ")));
    }
    Ok((request, operations))
}

fn design_to_change(top: &Path, run: &Value, id: &str) -> Result<(Value, Value), Failure> {
    let design = crate::design::show(top, id)?;
    let Some(read) = run["design_reads"].get(id).cloned() else {
        return board::err("E7026", format!("read design {id} with `design show {id}` before changing it; it may have changed"));
    };
    if newest_design_version(top, id)? != read {
        return board::err("E7026", format!("the design changed since you read it; read design {id} again and propose again"));
    }
    Ok((design, read))
}

fn new_design(request: &Value, id: String) -> Result<Value, Failure> {
    let title = request["title"].as_str().ok_or_else(|| Failure("E7001 a new design proposal needs `title`".into(), 1))?.to_string();
    let tab = request["tab"].as_str().ok_or_else(|| Failure("E7001 a new design proposal needs `tab`".into(), 1))?.to_string();
    Ok(json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": id,
        "title": title,
        "tab": tab,
        "elements": []
    }))
}

fn apply_design_change(design: &mut Value, operations: &[Value]) -> Result<Vec<crate::design::GivenElementId>, Failure> {
    let given = crate::design::apply(design, operations)?;
    crate::design::validate(design)?;
    Ok(given)
}

fn with_given_ids(reply: String, given: &[crate::design::GivenElementId]) -> String {
    match crate::design::given_ids(given) {
        Some(ids) => format!("{reply}\n{ids}"),
        None => reply,
    }
}

pub(crate) const NOTES_FAMILY: Family = Family { kind: crate::board::roles::NOTES_RUN, role: Some("worker") };

/// Every release notes run, in no order.
pub(crate) fn notes_runs(top: &Path) -> Vec<Value> {
    run_records(top, crate::board::roles::NOTES_RUN)
}

/// Starts a notes run for release `version`, its first note `message`.
pub(crate) fn start_notes_run(top: &Path, version: &str, message: &str) -> Result<Value, Failure> {
    start_workspace_run(top, NOTES_FAMILY, json!({"kind": "release", "id": version}), message)
}

/// Announces the vision as a root event when it differs from `seen`.
pub(crate) fn announce_vision(top: &Path, seen: &mut Option<Value>) {
    crate::tasks::store::announce(top, "vision", vision(top), seen);
}

/// Announces the personas as a root event when they differ from `seen`.
pub(crate) fn announce_personas(top: &Path, seen: &mut Option<Value>) {
    crate::tasks::store::announce(top, "personas", json!(personas(top)), seen);
}

/// A proposal's request fields: `text` as a JSON object, each linked id bare.
/// A field the request doesn't take is refused (D-105), so a misspelt one isn't
/// lost; `edit` says whether the proposal edits a record or creates one.
pub(crate) fn proposal_fields(kind: &str, edit: bool, text: &str) -> Result<Value, Failure> {
    let fields = match serde_json::from_str::<Value>(text) {
        Ok(v) if v.is_object() => bare_links(v),
        _ => return board::err("E7001", "the proposal's fields go in `text`, as a JSON object"),
    };
    let allowed: &[&str] = match (kind, edit) {
        ("task", false) => &["title", "body", "scope", "feature", "milestone", "dependsOn"],
        ("task", true) => &["title", "body", "feature", "milestone", "dependsOn", "rank"],
        ("feature", false) => &["title", "body", "milestone", "state"],
        ("feature", true) => &["title", "body", "milestone", "state", "rank"],
        ("milestone", false) => &["title", "body", "targetDate", "state"],
        _ => &["title", "body", "targetDate", "state", "rank"],
    };
    if let Some(k) = fields.as_object().into_iter().flat_map(|o| o.keys()).find(|k| !allowed.contains(&k.as_str())) {
        let edits = if edit { " that edits" } else { "" };
        return board::err("E7001", format!("a {kind} proposal{edits} takes {}; not `{k}`", allowed.join(", ")));
    }
    Ok(fields)
}

pub(crate) const SYSTEM_REVIEW_FAMILY: Family = Family { kind: crate::board::roles::SYSTEM_REVIEW_RUN, role: Some("reviewer") };

/// Records a new workspace run; its agent is launched apart.
pub(crate) fn start_workspace_run(top: &Path, family: Family, context: Value, message: &str) -> Result<Value, Failure> {
    let run = workspace_run(top, family, context, message)?;
    put_run(top, &run)?;
    Ok(run)
}

/// Every kind of workspace run, each kept in its own folder.
const RUN_KINDS: [&str; 4] =
    [STRATEGY_RUN, crate::board::roles::NOTES_RUN, crate::board::roles::DESIGN_RUN, crate::board::roles::SYSTEM_REVIEW_RUN];

/// Workspace run `rid` as its file holds it. `E7023` calls it an unknown `what`
/// and says why: it has no record, or its record can't be read.
pub(crate) fn read_run(top: &Path, rid: &str, what: &str) -> Result<Value, Failure> {
    for kind in RUN_KINDS {
        if let Some(run) = run_record(top, kind, rid).map_err(|e| Failure(unknown_run(what, rid, &e.0).0, e.1))? {
            return Ok(run);
        }
    }
    Err(unknown_run(what, rid, NO_RECORD))
}

/// `read_run`, read again for a short time while it fails.
pub(crate) fn read_run_with_retry(top: &Path, rid: &str, what: &str) -> Result<Value, Failure> {
    if !crate::board::task_model::valid_id(rid) {
        return read_run(top, rid, what);
    }
    jsonx::retry_read(|| read_run(top, rid, what))
}

/// Takes over the workspace runs a previous server left going: strategy and
/// design conversations stay open and are returned, any other run ends. `why`
/// is why the previous server stopped, when known.
pub(crate) fn recover_runs(top: &Path, why: Option<&str>) -> Result<Vec<Value>, Failure> {
    let mut open = vec![];
    for kind in RUN_KINDS {
        for run in run_records(top, kind).into_iter().filter(|r| r["state"] != "ended") {
            let rid = run["id"].as_str().unwrap_or("").to_string();
            let log = run_dir(top, kind).join(format!("{rid}.jsonl"));
            let why = why.map(String::from);
            let root = top.to_path_buf();
            open.extend(update_run(top, &rid.clone(), move |r| {
                if r["state"] == "ended" {
                    return Ok(None);
                }
                if matches!(kind, STRATEGY_RUN | crate::board::roles::DESIGN_RUN) {
                    // A migration may have moved the folder since the run started.
                    r["log"] = json!(log);
                    if r["state"] == "running" {
                        crate::board::run_usage::interrupted(r);
                    }
                    keep_open(r, &rid, why.as_deref());
                    return Ok(Some(r.clone()));
                }
                let text = crate::board::stops::restart_note("the Solace server restarted while an agent was working", why.as_deref());
                end_unfinished(r, "stopped", &text);
                crate::board::run_usage::ended_by_restart(&root, std::slice::from_ref(r), 0);
                Ok(None)
            })?);
        }
    }
    Ok(open)
}

/// Keeps conversation `run` open after a server restart. Its new session
/// refuses the agent it had. What that agent was working on is tried once more.
/// `why` is why the server stopped, when known.
fn keep_open(run: &mut Value, rid: &str, why: Option<&str>) {
    run["session"] = json!(unique_id());
    let restarted = |text: &str| crate::board::stops::restart_note(text, why);
    let text = if run["state"] != "running" {
        format!("{}.", restarted("The Solace server restarted"))
    } else if run["restart_retried"] == true {
        run["state"] = json!("waiting");
        format!("{}, so Solace stopped retrying.", restarted("The Solace server restarted again while the agent was working"))
    } else {
        // A run stopped before its first agent was briefed is retried for its first message.
        if run["notes_seen"].is_null() {
            let brief = crate::board::delivery::brief_mark(run);
            crate::board::delivery::record(run, &brief, false);
        }
        run["restart_retried"] = json!(true);
        format!("{}. Solace is trying again with a fresh agent.", restarted("The Solace server restarted while the agent was working"))
    };
    note(run, "solace", Some(rid), &text);
}

/// Whether message `m` is from the agent `run` has now, or from the server for it.
pub(crate) fn from_current_agent(run: &Value, m: &Value) -> bool {
    run["session"].is_null() || run["session"] == m["session"]
}

/// The workspace runs still open, by id and kind.
pub(crate) fn open_runs(top: &Path) -> Vec<Value> {
    let open = |kind: &'static str| {
        run_records(top, kind).into_iter().filter(|r| r["state"] != "ended").map(move |r| json!({"run": r["id"], "kind": kind}))
    };
    RUN_KINDS.into_iter().flat_map(open).collect()
}

const NO_RECORD: &str = "it has no record";

/// The refusal of `what` `rid`, which `reason` says is unknown.
fn unknown_run(what: &str, rid: &str, reason: &str) -> Failure {
    Failure(format!("E7023 unknown {what} {rid}: {reason}"), 1)
}

/// The run `rid` of `kind` that `read` found, or the reply that says why it is
/// unknown: `404` without a record, `500` for one that can't be read.
fn known_run(kind: &str, rid: &str, read: Result<Option<Value>, Failure>) -> Result<Value, (u16, Failure)> {
    let unknown = |reason: &str| unknown_run(&format!("{kind} run"), rid, reason);
    match read {
        Ok(Some(run)) => Ok(run),
        Ok(None) => Err((404, unknown(NO_RECORD))),
        Err(e) => Err((500, unknown(&e.0))),
    }
}

/// `run_record`, looked for again before a run is said to have no record.
fn find_run_record(top: &Path, kind: &str, rid: &str) -> Result<Option<Value>, Failure> {
    if !crate::board::task_model::valid_id(rid) {
        return Ok(None);
    }
    jsonx::look_again(|| run_record(top, kind, rid))
}

/// Ends workspace run `run`, which didn't finish, with `outcome`: `why` is its
/// last note, and its `reason` apart from the transcript.
pub(crate) fn end_unfinished(run: &mut Value, outcome: &str, why: &str) {
    let rid = run["id"].as_str().unwrap_or("").to_string();
    note(run, "solace", Some(&rid), why);
    run["reason"] = json!(why);
    end_strategy(run, outcome);
}

/// A new workspace run of `family` on `context`, on its role's model, its
/// first note `message`; not recorded yet.
pub(crate) fn workspace_run(top: &Path, family: Family, context: Value, message: &str) -> Result<Value, Failure> {
    let m = family_model(&system()?, &json!({}), family)?;
    let mut run = new_run(top, family, &m, context);
    let id = run["id"].as_str().unwrap_or("").to_string();
    note(&mut run, "solace", Some(&id), message);
    Ok(run)
}

/// A new workspace run of `family` on `context`, on model `m`, with no notes yet.
fn new_run(top: &Path, family: Family, m: &Value, context: Value) -> Value {
    let id = unique_id();
    let log = run_dir(top, family.kind).join(format!("{id}.jsonl"));
    json!({"id": id, "kind": family.kind, "model": m["id"],
        "effort": m["effort"], "state": "running", "started": now(), "startedNanos": crate::now_nanos(),
        "log": log, "context": context, "notes": [], "questions": []})
}
