//! The error log (D-266): one log per computer, beside Solace's own settings,
//! of what goes wrong in Solace itself. Every error Solace prints goes through
//! `error`, which prints it and adds an entry; a crash adds one through the
//! panic hook. Each severity is its own file of JSON lines with its own size
//! limit, so events never push errors out. Logging never fails or blocks the
//! work it records, and an entry never holds a known key or the home folder.

use serde_json::{Map, Value};
use std::cell::Cell;
use std::fmt::Display;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
#[cfg(test)]
#[path = "error_log_tests.rs"]
mod tests;

/// The bytes one severity's file holds before its older half is dropped.
const LIMIT: u64 = 1 << 20;

/// How long an entry's repeats are counted before it is written again.
const QUIET: Duration = Duration::from_secs(60);

/// How many different entries of one log have their repeats counted at once.
const COUNTED: usize = 64;

/// The lines of a crash's stack trace an entry keeps.
const FRAMES: usize = 80;

/// Environment variables whose names end so hold keys.
const KEY_ENDINGS: [&str; 4] = ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD"];

/// Shorter values are not taken for keys, so common words are left alone.
const SHORTEST_KEY: usize = 8;

thread_local! {
    static LOGGING: Cell<bool> = const { Cell::new(false) };
    static TEST_LOG: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

static SEEN: Mutex<Vec<Held>> = Mutex::new(Vec::new());

static SERVED: OnceLock<PathBuf> = OnceLock::new();

static SERVER: OnceLock<String> = OnceLock::new();

/// How serious an entry is; each severity has its own file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Severity {
    Error,
    Refused,
    Event,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Refused => "refused",
            Severity::Event => "event",
        }
    }
}

/// What one entry says beyond what every entry carries. A field left `None`
/// or empty isn't known, and is left out.
#[derive(Default)]
pub(crate) struct Entry {
    /// The function that reported it, as `module.name`.
    pub(crate) function: &'static str,
    pub(crate) message: String,
    pub(crate) cause: Option<String>,
    pub(crate) code: Option<String>,
    /// The command or action it happened in.
    pub(crate) action: Option<String>,
    pub(crate) exit: Option<i32>,
    pub(crate) crash: Option<Value>,
    /// The server start the entry is about, when not this process's own.
    pub(crate) server: Option<String>,
    /// How a server stopped: why, how long it ran and the runs it left open.
    pub(crate) stop: Option<Value>,
    /// The kind of file system the workspace is on.
    pub(crate) file_system: Option<String>,
    /// The system start a server began in.
    pub(crate) system_start: Option<String>,
    /// The run it is about, when not the one this process works for.
    pub(crate) run: Option<RunFacts>,
    /// How long the run took, in seconds.
    pub(crate) seconds: Option<u64>,
    /// How the run ended.
    pub(crate) outcome: Option<String>,
}

#[derive(Clone, Default)]
struct ProjectFacts {
    workspace: Option<PathBuf>,
    folder: Option<String>,
    version: Option<String>,
    commit: Option<String>,
}

/// Prints `message`, with `cause` after it, as an error, and logs both.
pub(crate) fn error(function: &'static str, message: &str, cause: Option<&dyn Display>) {
    report(Entry { function, message: message.into(), cause: cause.map(|c| c.to_string()), ..Entry::default() });
}

/// Prints `message` with `detail` after it, as an error, but logs `message`
/// alone: `detail` is text the log never holds, such as a task message.
pub(crate) fn error_withholding(function: &'static str, message: &str, detail: &str) {
    print_error(&printed(message, Some(detail)));
    log(Severity::Error, Entry { function, message: message.into(), ..Entry::default() });
}

/// Starts a server's entries: each one after this carries the start's id,
/// `id` when the app gave one, and names `top` as its workspace when the
/// working folder doesn't say. Returns the start's id.
pub(crate) fn server_started(top: &Path, id: Option<String>) -> String {
    let _ = SERVED.set(top.to_path_buf());
    let id = SERVER.get_or_init(|| id.unwrap_or_else(crate::unique_id)).clone();
    log_start(&id);
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(QUIET);
            write_quiet();
        }
    });
    id
}

/// Logs every crash, with its place and stack trace, before the hook that
/// was set before prints it.
pub(crate) fn record_crashes() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if folder().is_some() {
            log(Severity::Error, crash(info));
        }
        previous(info);
    }));
}

/// Adds an entry to the log. Nothing here fails or waits on the work being
/// logged: an entry that can't be written is dropped.
pub(crate) fn log(severity: Severity, entry: Entry) {
    // An error inside logging is not logged again.
    if LOGGING.try_with(|l| l.replace(true)).unwrap_or(true) {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write_entry(severity, entry)));
    let _ = LOGGING.try_with(|l| l.set(false));
}

/// Runs `f` with the log in `dir`; without it, a test logs nothing.
#[cfg(test)]
pub(crate) fn with_log<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
    let old = TEST_LOG.with(|p| p.replace(Some(dir.to_path_buf())));
    let out = f();
    TEST_LOG.with(|p| *p.borrow_mut() = old);
    out
}

fn crash(info: &std::panic::PanicHookInfo) -> Entry {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().map(|s| unquoted(s)))
        .unwrap_or_default();
    let trace: Vec<String> = std::backtrace::Backtrace::force_capture().to_string().lines().take(FRAMES).map(String::from).collect();
    let mut crash = Map::new();
    put(&mut crash, "place", info.location().map(|l| format!("{}:{}", l.file(), l.line())));
    put(&mut crash, "backtrace", Some(trace.join("\n")));
    Entry { message, crash: Some(Value::Object(crash)), ..Entry::default() }
}

fn write_entry(severity: Severity, entry: Entry) {
    let Some(dir) = folder() else { return };
    let now = Instant::now();
    let key = format!("{}|{}", dir.display(), key(severity, &entry));
    if repeated(&mut lock(&SEEN), &key, now) {
        return;
    }
    let settings = settings();
    let mut line = entry_json(severity, entry, &settings);
    scrub(&mut line, &secrets(&settings), home().as_deref());
    let text = format!("{line}\n");
    let held = Held { key, dir: dir.clone(), severity, line, at: now, repeats: 0, last: None };
    let done = hold(&mut lock(&SEEN), held, now);
    done.into_iter().for_each(write_repeats);
    let _ = append(&dir, severity, &text);
}

/// The log's folder; in a test, only the one `with_log` names.
pub(crate) fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        return TEST_LOG.with(|p| p.borrow().clone());
    }
    Some(folder_beside(&crate::board::setup::config_path()))
}

/// The log's folder beside the system settings file `config`.
fn folder_beside(config: &Path) -> PathBuf {
    config.with_file_name("log")
}

fn path(dir: &Path, severity: Severity) -> PathBuf {
    dir.join(format!("{}.jsonl", severity.as_str()))
}

/// Appends one whole line in a single write, so writers in other processes
/// never split it, then trims the file when it has passed its limit.
fn append(dir: &Path, severity: Severity, line: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = path(dir, severity);
    let mut file = fs::OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(line.as_bytes())?;
    if file.metadata()?.len() > LIMIT {
        trim(&path);
    }
    Ok(())
}

/// Keeps the newer half of `path`, from a line's start. A writer that finds
/// another trimming leaves it to that one.
fn trim(path: &Path) {
    let Ok(Some(_trimming)) = crate::fsx::try_lock_file(&path.with_extension("lock")) else { return };
    let Ok(bytes) = fs::read(path) else { return };
    if bytes.len() as u64 <= LIMIT {
        return;
    }
    let cut = bytes.len() - (LIMIT / 2) as usize;
    let start = bytes[cut..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |at| cut + at + 1);
    let _ = crate::fsx::write_atomic(path, &bytes[start..]);
}

fn key(severity: Severity, e: &Entry) -> String {
    let place = e.crash.as_ref().map(|c| c["place"].clone());
    let run = e.run.as_ref().map(|r| r.run.as_str());
    format!(
        "{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        severity.as_str(),
        e.function,
        e.message,
        e.cause,
        e.code,
        e.action,
        place,
        e.server,
        run
    )
}

fn entry_json(severity: Severity, e: Entry, settings: &Settings) -> Value {
    let project = project_facts();
    let mut m = Map::new();
    put(&mut m, "time", Some(chrono::Utc::now().to_rfc3339()));
    put(&mut m, "severity", Some(severity.as_str()));
    put(&mut m, "code", e.code);
    put(&mut m, "message", Some(e.message));
    put(&mut m, "cause", e.cause);
    put(&mut m, "function", Some(e.function));
    put(&mut m, "action", e.action);
    put(&mut m, "program", Some(program()));
    put(&mut m, "os", Some(std::env::consts::OS));
    put(&mut m, "version", Some(env!("CARGO_PKG_VERSION")));
    put(&mut m, "projectVersion", project.version);
    put(&mut m, "commit", project.commit);
    put(&mut m, "workspace", project.workspace.as_ref().map(|w| w.display().to_string()));
    put(&mut m, "project", project.folder);
    run_fields(&mut m, project.workspace.as_deref(), settings, e.run);
    put(&mut m, "seconds", e.seconds);
    put(&mut m, "outcome", e.outcome);
    put(&mut m, "exit", e.exit);
    put(&mut m, "freeMemoryBytes", free_memory());
    put(&mut m, "server", e.server.or_else(|| SERVER.get().cloned()));
    put(&mut m, "crash", e.crash);
    put(&mut m, "stop", e.stop);
    put(&mut m, "fileSystem", e.file_system);
    put(&mut m, "systemStart", e.system_start);
    Value::Object(m)
}

fn put(m: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    match value.map(Into::into) {
        Some(Value::String(s)) if s.is_empty() => {}
        Some(v) => {
            m.insert(key.to_string(), v);
        }
        None => {}
    }
}

/// The project the working folder is in, or the served workspace: looked up
/// once per project, since its git commit takes a command to find.
fn project_facts() -> ProjectFacts {
    static KNOWN: Mutex<Vec<(PathBuf, ProjectFacts)>> = Mutex::new(Vec::new());
    let Some(root) = crate::Store::root().ok().or_else(|| SERVED.get().cloned()) else { return ProjectFacts::default() };
    if let Some((_, known)) = lock(&KNOWN).iter().find(|(r, _)| *r == root) {
        return known.clone();
    }
    let top = crate::scope::top(&root);
    let facts = ProjectFacts {
        folder: root.strip_prefix(&top).ok().map(|p| if p.as_os_str().is_empty() { ".".to_string() } else { p.display().to_string() }),
        version: crate::versions::at(&root),
        commit: commit(&top),
        workspace: Some(top),
    };
    lock(&KNOWN).push((root, facts.clone()));
    facts
}

/// The run an entry is about, the one it names or else the one this process
/// works for: its task, the kind of run, and its model and agent.
fn run_fields(m: &mut Map<String, Value>, top: Option<&Path>, settings: &Settings, named: Option<RunFacts>) {
    let Some(facts) = named.or_else(|| this_run(top)) else { return };
    let agent = facts.model.as_deref().and_then(|id| settings.agents.iter().find(|(m, _)| m == id)).map(|(_, a)| a.clone());
    put(m, "runKind", facts.kind);
    put(m, "agent", agent);
    put(m, "model", facts.model);
    put(m, "task", facts.task);
    put(m, "run", Some(facts.run).filter(|r| !r.is_empty()));
}

/// Which Solace program this is: the server, an agent's tool server, or the command line.
fn program() -> &'static str {
    static PROGRAM: OnceLock<&'static str> = OnceLock::new();
    PROGRAM.get_or_init(|| match std::env::args_os().nth(1).as_ref().and_then(|a| a.to_str()) {
        Some("serve") => "serve",
        Some("mcp") => "mcp",
        _ => "cli",
    })
}

fn free_memory() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kib| kib * 1024)
}

/// The keys Solace knows of: those pasted on the Settings page, and those in
/// the environment, named by a model or by how their name ends.
fn secrets(settings: &Settings) -> Vec<String> {
    let mut found = settings.keys.clone();
    for (name, value) in std::env::vars_os() {
        let (Some(name), Some(value)) = (name.to_str(), value.to_str()) else { continue };
        if settings.key_envs.iter().any(|k| k == name) || KEY_ENDINGS.iter().any(|end| name.ends_with(end)) {
            found.push(value.to_string());
        }
    }
    found.retain(|k| k.len() >= SHORTEST_KEY);
    found
}

fn home() -> Option<String> {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).ok().filter(|h| h.len() > 1)
}

/// Replaces each of `secrets` in every text of `v`, and writes `home` as `~`.
fn scrub(v: &mut Value, secrets: &[String], home: Option<&str>) {
    match v {
        Value::String(s) => {
            for key in secrets {
                if s.contains(key.as_str()) {
                    *s = s.replace(key.as_str(), "[key]");
                }
            }
            if let Some(home) = home
                && s.contains(home)
            {
                *s = s.replace(home, "~");
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| scrub(i, secrets, home)),
        Value::Object(fields) => fields.values_mut().for_each(|f| scrub(f, secrets, home)),
        _ => {}
    }
}

/// The command a line ran, without its operands: `submit`, `task done`.
fn action(words: &[&str]) -> String {
    const GROUPS: [&str; 7] = ["task", "session", "work", "design", "drafts", "strategy", "review"];
    match words {
        [group, verb, ..] if GROUPS.contains(group) => format!("{group} {verb}"),
        [first, ..] => first.to_string(),
        [] => String::new(),
    }
}

/// The error code a message starts with, such as `E1001`.
pub(crate) fn code(message: &str) -> Option<String> {
    let first = message.split_whitespace().next()?;
    let digits = first.strip_prefix('E')?;
    (digits.len() >= 4 && digits.chars().all(|c| c.is_ascii_digit())).then(|| first.to_string())
}

fn printed(message: &str, cause: Option<&str>) -> String {
    match cause {
        Some(cause) => format!("{message}: {cause}"),
        None => message.to_string(),
    }
}

fn print_error(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A written entry whose repeats are counted until its quiet time has passed.
struct Held {
    key: String,
    dir: PathBuf,
    severity: Severity,
    line: Value,
    at: Instant,
    repeats: u64,
    /// When it last repeated.
    last: Option<String>,
}

/// What entries take from Solace's settings files: the keys they hold, the
/// variables a model names for its key, and each model's agent.
#[derive(Clone, Default)]
struct Settings {
    keys: Vec<String>,
    key_envs: Vec<String>,
    agents: Vec<(String, String)>,
}

/// Writes every repeat still held, as a program finishes.
pub(crate) fn flush() {
    let held = take_held(&mut lock(&SEEN), |_| true);
    held.into_iter().for_each(write_repeats);
}

/// Counts a repeat of the entry `key` while its quiet time lasts.
fn repeated(seen: &mut [Held], key: &str, now: Instant) -> bool {
    let Some(h) = seen.iter_mut().find(|h| h.key == key && now.duration_since(h.at) < QUIET) else { return false };
    h.repeats += 1;
    h.last = Some(chrono::Utc::now().to_rfc3339());
    true
}

/// Starts counting `new`'s repeats, and gives back the entries whose counting
/// has ended: those past their quiet time, one of the same key, and the
/// oldest of its log when too many of that log are counted.
fn hold(seen: &mut Vec<Held>, new: Held, now: Instant) -> Vec<Held> {
    let mut done = take_held(seen, |h| now.duration_since(h.at) >= QUIET || h.key == new.key);
    let same_log = |h: &Held| h.dir == new.dir;
    if seen.iter().filter(|h| same_log(h)).count() >= COUNTED
        && let Some(oldest) = seen.iter().enumerate().filter(|(_, h)| same_log(h)).min_by_key(|(_, h)| h.at).map(|(i, _)| i)
    {
        done.push(seen.remove(oldest));
    }
    seen.push(new);
    done
}

fn take_held(seen: &mut Vec<Held>, done: impl Fn(&Held) -> bool) -> Vec<Held> {
    let (done, kept): (Vec<Held>, Vec<Held>) = std::mem::take(seen).into_iter().partition(|h| done(h));
    *seen = kept;
    done
}

/// Writes the repeats of entries whose quiet time has passed, for a server
/// that may log nothing more for a long while.
fn write_quiet() {
    let now = Instant::now();
    let done = take_held(&mut lock(&SEEN), |h| now.duration_since(h.at) >= QUIET);
    done.into_iter().for_each(write_repeats);
}

/// Writes the repeats an entry held as one entry with their count, at the
/// time of the last one.
fn write_repeats(mut h: Held) {
    let Some(last) = h.last.take() else { return };
    h.line["time"] = last.into();
    h.line["count"] = h.repeats.into();
    let _ = append(&h.dir, h.severity, &format!("{}\n", h.line));
}

fn run_record(top: &Path, task: &str, run: &str) -> Option<Value> {
    let shared = crate::board::task_model::store_dir(top).join(format!("{task}.json"));
    [crate::board::task_model::local_path(&shared), shared]
        .iter()
        .filter_map(|p| crate::jsonx::read_opt(p))
        .find_map(|t| t["runs"].as_array()?.iter().find(|r| r["id"] == run).cloned())
}

/// The settings entries need, read again only when a settings file changes,
/// so a burst of errors doesn't reread them for each entry.
fn settings() -> Settings {
    type Stamps = Vec<(PathBuf, Option<std::time::SystemTime>)>;
    static READ: Mutex<Option<(Stamps, Settings)>> = Mutex::new(None);
    let stamps: Stamps = [crate::board::setup::keys_path(), crate::board::setup::config_path()]
        .into_iter()
        .map(|f| {
            let modified = fs::metadata(&f).and_then(|m| m.modified()).ok();
            (f, modified)
        })
        .collect();
    if let Some((read, settings)) = lock(&READ).as_ref()
        && *read == stamps
    {
        return settings.clone();
    }
    let settings = read_settings();
    *lock(&READ) = Some((stamps, settings.clone()));
    settings
}

fn read_settings() -> Settings {
    let pasted = crate::jsonx::read_opt(&crate::board::setup::keys_path()).unwrap_or_default();
    let keys = pasted.as_object().into_iter().flat_map(|keys| keys.values()).filter_map(|k| k.as_str().map(String::from)).collect();
    let models = crate::board::setup::system().map(|s| s["models"].clone()).unwrap_or_default();
    let models = models.as_array().cloned().unwrap_or_default();
    Settings {
        keys,
        key_envs: models.iter().filter_map(|m| m["endpoint"]["key_env"].as_str().map(String::from)).collect(),
        agents: models.iter().filter_map(|m| Some((m["id"].as_str()?.to_string(), m["agent"].as_str()?.to_string()))).collect(),
    }
}

/// The git commit `top` is at. Run directly, since logging writes nothing
/// inside a project.
fn commit(top: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(top)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let commit = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !commit.is_empty()).then_some(commit)
}

/// Logs the start of server `id`.
pub(crate) fn log_start(id: &str) {
    log(
        Severity::Event,
        Entry {
            function: "board::server.serve",
            message: "server started".into(),
            server: Some(id.into()),
            file_system: project_facts().workspace.and_then(|top| crate::fsx::file_system(&top)),
            system_start: system_start(),
            ..Entry::default()
        },
    );
}

/// The entries of `severity` the log holds, oldest first; a line that isn't
/// whole JSON is skipped.
pub(crate) fn logged(severity: Severity) -> Vec<Value> {
    let Some(dir) = folder() else { return vec![] };
    let bytes = fs::read(path(&dir, severity)).unwrap_or_default();
    bytes.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).collect()
}

/// The run an entry is about: its task (none for a workspace run), its id,
/// kind and model.
#[derive(Clone, Default)]
pub(crate) struct RunFacts {
    pub(crate) task: Option<String>,
    pub(crate) run: String,
    pub(crate) kind: Option<String>,
    pub(crate) model: Option<String>,
}

/// The facts run record `run` of task `task` holds.
pub(crate) fn run_facts(task: Option<&str>, run: &Value) -> RunFacts {
    let text = |v: &Value| v.as_str().map(String::from);
    RunFacts {
        task: task.map(String::from),
        run: run["id"].as_str().unwrap_or("").to_string(),
        kind: text(&run["kind"]),
        model: text(&run["model"]),
    }
}

/// The run this process works for, from its agent's environment.
fn this_run(top: Option<&Path>) -> Option<RunFacts> {
    use crate::board::runs;
    if let Some((task, run)) = runs::context() {
        let mut record = top.and_then(|top| run_record(top, &task, &run)).unwrap_or_default();
        record["id"] = Value::from(run);
        return Some(run_facts(Some(&task), &record));
    }
    let others =
        [(runs::strategy_context(), "strategy"), (runs::design_context(), "design"), (runs::system_review_context(), "system review")];
    others.into_iter().find_map(|(run, kind)| run.map(|run| RunFacts { run, kind: Some(kind.to_string()), ..RunFacts::default() }))
}

/// Prints `entry`'s message, with its cause after it, as an error, and logs it.
pub(crate) fn report(entry: Entry) {
    print_error(&printed(&entry.message, entry.cause.as_deref()));
    log(Severity::Error, entry);
}

/// Folder `folder` as an entry's `workspace` holds it.
pub(crate) fn as_logged(folder: &Path) -> String {
    let mut text = Value::from(folder.display().to_string());
    scrub(&mut text, &[], home().as_deref());
    text.as_str().unwrap_or_default().to_string()
}

/// Logs a fault of Solace that failed an agent's command: the command and the
/// fault's cause, never its message, which can quote project code.
pub(crate) fn command_fault(function: &'static str, words: &[&str], failure: &crate::Failure) {
    let entry = Entry {
        function,
        message: "an agent's command failed on a fault in Solace".into(),
        cause: failure.cause(),
        code: code(&failure.0),
        action: Some(action(words)),
        exit: Some(failure.exit()),
        ..Entry::default()
    };
    log(Severity::Error, entry);
}

/// A crash's message up to the first text it quotes, which can be project code.
fn unquoted(message: &str) -> String {
    const UNWRAPPED: &str = "called `Result::unwrap()` on an `Err` value";
    let own = if message.starts_with(UNWRAPPED) { UNWRAPPED.len() } else { 0 };
    match ["`", "\"", " '"].iter().filter_map(|quote| message[own..].find(quote)).min() {
        Some(at) => format!("{}…", message[..own + at].trim_end()),
        None => message.to_string(),
    }
}

/// An id that changes each time the computer or WSL starts; `None` where the
/// system doesn't give one as Linux does.
fn system_start() -> Option<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().to_string()).filter(|id| !id.is_empty())
}
