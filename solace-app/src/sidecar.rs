//! Starts and checks the `solace serve` sidecar for a workspace: its process,
//! the banner it prints, and the health it reports.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The bundled CLI, next to the app's executable (Tauri's externalBin).
fn solace_bin() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let beside = exe.with_file_name("solace");
    if beside.exists() {
        beside
    } else {
        "solace".into()
    }
}

/// The user's login-shell PATH: a GUI launch gets a bare one, and agents,
/// gleam and bun need the shell's.
fn login_path() -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let mut cmd = Command::new(shell);
    crate::without_appimage(&mut cmd);
    let out = cmd.args(["-lc", "printf %s \"$PATH\""]).output().ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !path.is_empty()).then_some(path)
}

/// The port of a server already holding `root`, when it answers. On Windows
/// the project is in the distro, out of the app's reach.
pub(crate) fn running_port(root: &Path) -> Option<u16> {
    let port = if cfg!(windows) {
        crate::wsl::running_port(root)?
    } else {
        locked_port(root)?
    };
    answers(port).then_some(port)
}

/// Whether a Solace server answers on `port`.
fn answers(port: u16) -> bool {
    http_ok(port, "/projects")
}

/// Starts `solace serve --port <port>` in `root` as start `id`, handing it
/// `handoff`; its port, or what it said when it stopped.
fn spawn(
    root: &Path,
    port: u16,
    id: &str,
    handoff: Option<&serde_json::Value>,
) -> Result<(Child, u16), String> {
    let options = serve_options(id, handoff);
    let mut cmd = if cfg!(windows) {
        crate::wsl::serve(root, port, &options)
    } else {
        local_serve(root, port, &options)
    };
    // On Windows the server's life is tied to this input staying open (`stop`).
    let input = if cfg!(windows) {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    cmd.stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = cmd.spawn();
    let mut child = started.map_err(|e| {
        format!(
            "couldn't start {}: {e}",
            cmd.get_program().to_string_lossy()
        )
    })?;
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let addr = match read_banner(&mut out) {
        Ok(addr) => addr,
        Err(said) => {
            let _ = child.wait();
            let mut err = String::new();
            let _ = child.stderr.take().unwrap().read_to_string(&mut err);
            return Err(format!("{said}{err}").trim().to_string());
        }
    };
    // Keep draining stdout so the server never blocks on a full pipe.
    std::thread::spawn(move || std::io::copy(&mut out, &mut std::io::sink()));
    // Its stderr too: the server reports there, and a full pipe would
    // block the thread writing, maybe while it holds a lock. Write
    // errors (a launcher may close the app's stderr) don't stop the reading.
    let mut err = child.stderr.take().unwrap();
    let output = std::sync::Arc::new(std::sync::Mutex::new(Output::default()));
    let kept = output.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = err.read(&mut buf) {
            if n == 0 {
                break;
            }
            let _ = std::io::stderr().write_all(&buf[..n]);
            kept.lock().unwrap().add(&buf[..n]);
        }
    });
    let port = addr
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or(port);
    if cfg!(windows) && !answers_from_windows(port) {
        stop(Some(child), "Windows couldn't reach it");
        return Err(format!(
            "Solace started, but Windows can't reach it on port {port}. \
             Try running `wsl --shutdown` in a terminal, then open Solace again."
        ));
    }
    remember(&child, root, id, port, output);
    Ok((child, port))
}

/// Ends the sidecar. A server the app started is asked first, with `reason`,
/// so it logs its own stop; one that doesn't end gets SIGTERM, a moment to
/// finish, then SIGKILL. Running agents are in their own groups; the next
/// `serve` recovers them. On Windows the server is in the distro, so closing
/// its input asks `solace-desktop` to do the same there, and the last step
/// only ends `wsl.exe`.
pub(crate) fn stop(child: Option<Child>, reason: &str) {
    if let Some(mut child) = child {
        let port = forget(child.id());
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        if port.is_some_and(|port| asked_to_stop(&mut child, port, reason)) {
            return;
        }
        drop(child.stdin.take());
        #[cfg(unix)]
        // SAFETY: `child` is a process this app spawned and has not reaped,
        // so its id is live and SIGTERM is valid for it.
        unsafe {
            libc::kill(child.id() as i32, libc::SIGTERM)
        };
        ended_within(&mut child, Duration::from_secs(2));
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub(crate) fn health(port: u16) -> Health {
    match http_status(port, "/health") {
        Some(200) => Health::Healthy,
        Some(503) => Health::Busy,
        // A server built before the health route still answers `/projects`.
        Some(404) if answers(port) => Health::Healthy,
        _ => Health::Unanswered,
    }
}

fn http_ok(port: u16, path: &str) -> bool {
    http_status(port, path) == Some(200)
}

/// Starts a server on `port`, falling back to any free port when it is taken.
/// It is handed what the app kept for `root`; a start that fails leaves that
/// for the next try.
pub(crate) fn start_server(root: &Path, port: u16) -> Result<(Child, u16), String> {
    let usable = |port| {
        if cfg!(windows) {
            crate::wsl::free_port(port)
        } else {
            port
        }
    };
    let id = new_start_id();
    let handoff = take_handoff(root);
    let started = match spawn(root, usable(port), &id, handoff.as_ref()) {
        Err(e) if e.contains("in use") || e.contains("Address") => {
            spawn(root, usable(0), &id, handoff.as_ref())
        }
        other => other,
    };
    if let (Err(_), Some(handoff)) = (&started, handoff) {
        HANDOFFS
            .lock()
            .unwrap()
            .push((root.to_path_buf(), fitted(&handoff)));
    }
    started
}

#[test]
fn http_ok_reads_the_reply_status() {
    assert!(http_ok(serve_routes(|_| "200 OK", 1), "/health"));
    assert!(!http_ok(
        serve_routes(|_| "503 Service Unavailable", 1),
        "/health"
    ));
    assert!(!http_ok(serve_routes(|_| "404 Not Found", 1), "/health"));
    assert!(answers(serve_routes(|_| "200 OK", 1)));
}

/// What a Solace server on a port says about its task server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Health {
    Healthy,
    /// The task server is still working on an operation; leave it alone.
    Busy,
    /// No reply, or the task server has stopped.
    Unanswered,
}

fn http_status(port: u16, path: &str) -> Option<u16> {
    http_request(port, "GET", path, "", Duration::from_secs(2))
}

#[test]
fn health_tells_a_busy_server_from_a_stopped_one() {
    assert_eq!(health(serve_routes(|_| "200 OK", 1)), Health::Healthy);
    assert_eq!(
        health(serve_routes(|_| "503 Service Unavailable", 1)),
        Health::Busy
    );
    assert_eq!(
        health(serve_routes(|_| "500 Internal Server Error", 1)),
        Health::Unanswered
    );
}

#[test]
fn health_falls_back_when_the_server_has_no_health_route() {
    assert_eq!(
        health(serve_routes(
            |path| if path == "/health" {
                "404 Not Found"
            } else {
                "200 OK"
            },
            2
        )),
        Health::Healthy
    );
    assert_eq!(
        health(serve_routes(|_| "404 Not Found", 2)),
        Health::Unanswered
    );
}

#[cfg(test)]
pub(crate) fn serve_routes(status_for: fn(&str) -> &'static str, count: usize) -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..count {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 256];
            let n = stream.read(&mut request).unwrap_or(0);
            let text = String::from_utf8_lossy(&request[..n]).to_string();
            let path = text.split(' ').nth(1).unwrap_or("");
            let status = status_for(path);
            let _ = stream
                .write_all(format!("HTTP/1.0 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes());
        }
    });
    port
}

/// The port in `root`'s serve lock. The port in the file is trusted only
/// while its lock is held (D-80).
fn locked_port(root: &Path) -> Option<u16> {
    let path = root.join(".solace/serve.lock");
    let f = fs::OpenOptions::new().write(true).open(&path).ok()?;
    if f.try_lock().is_ok() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
    Some(v["port"].as_u64()? as u16)
}

/// Whether a server just started in the distro answers from Windows. WSL
/// carries a new port across a moment after the server says it's listening.
fn answers_from_windows(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if answers(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// `solace serve --port <port>` with `options`, run directly, in `root`.
fn local_serve(root: &Path, port: u16, options: &[String]) -> Command {
    let bin = solace_bin();
    let mut cmd = Command::new(&bin);
    cmd.args(["serve", "--port", &port.to_string()])
        .args(options)
        .current_dir(root)
        .env("SOLACE_BIN", &bin);
    crate::without_appimage(&mut cmd);
    if let Some(path) = login_path() {
        cmd.env("PATH", path);
    }
    // The server ends with the app, even when the app is killed or crashes.
    // The signal follows the thread that spawns it, and survives the server's
    // `exec` restart, so it must be spawned from a thread that lives as long
    // as the app (`open_project`'s command thread or `supervisor`'s own).
    #[cfg(target_os = "linux")]
    // SAFETY: `pre_exec` runs in the forked child; the calls below are
    // async-signal-safe and only set the parent-death signal.
    unsafe {
        use std::os::unix::process::CommandExt;
        let parent = libc::getpid();
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
    cmd
}

/// Reads the server's output up to its "Solace listening on http://" line and
/// returns the address after it. Anything `wsl.exe` or the launcher prints
/// first is skipped. When the output ends without the line, everything read
/// comes back as the error.
fn read_banner(out: &mut impl BufRead) -> Result<String, String> {
    let mut seen = String::new();
    loop {
        let mut line = String::new();
        if !matches!(out.read_line(&mut line), Ok(n) if n > 0) {
            return Err(seen);
        }
        if let Some(addr) = line.trim().strip_prefix("Solace listening on http://") {
            return Ok(addr.to_string());
        }
        seen.push_str(&line);
    }
}

#[test]
fn the_banner_is_found_on_the_first_line() {
    let mut out = std::io::Cursor::new("Solace listening on http://127.0.0.1:4321\nmore\n");
    assert_eq!(read_banner(&mut out).unwrap(), "127.0.0.1:4321");
    let mut rest = String::new();
    out.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "more\n");
}

#[test]
fn the_banner_is_found_after_other_lines() {
    let mut out = std::io::Cursor::new("welcome\r\n\nSolace listening on http://[::1]:99\r\n");
    assert_eq!(read_banner(&mut out).unwrap(), "[::1]:99");
}

#[test]
fn a_missing_banner_returns_what_was_printed() {
    let mut out = std::io::Cursor::new("one\ntwo no newline");
    assert_eq!(read_banner(&mut out).unwrap_err(), "one\ntwo no newline");
    assert_eq!(read_banner(&mut std::io::Cursor::new("")).unwrap_err(), "");
}

/// The most lines of a server's error output the app keeps, and the longest line.
const OUTPUT_LINES: usize = 20;

const LINE_LIMIT: usize = 500;

/// How long a server asked to stop has to answer and end by itself.
const STOP_WAIT: Duration = Duration::from_secs(1);

/// The last lines of a server's error output: what it said before a crash it
/// couldn't log itself, such as a stack overflow.
#[derive(Default)]
pub(crate) struct Output {
    lines: std::collections::VecDeque<String>,
    partial: String,
}

/// A server this app started: its start ID, workspace, port, start time and
/// error output.
struct Started {
    pid: u32,
    root: PathBuf,
    id: String,
    port: u16,
    at: Instant,
    output: std::sync::Arc<std::sync::Mutex<Output>>,
}

static STARTED: std::sync::Mutex<Vec<Started>> = std::sync::Mutex::new(Vec::new());

/// What the next server started in each workspace is told: how the one before
/// it ended, and the errors the app met there meanwhile.
static HANDOFFS: std::sync::Mutex<Vec<(PathBuf, serde_json::Value)>> =
    std::sync::Mutex::new(Vec::new());

fn new_start_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("app-{nanos:x}-{:x}", std::process::id())
}

/// `solace serve`'s options for start `id`, with what the app hands it.
fn serve_options(id: &str, handoff: Option<&serde_json::Value>) -> Vec<String> {
    let mut options = vec!["--start-id".to_string(), id.to_string()];
    if let Some(handoff) = handoff {
        // Hex crosses `wsl.exe`'s command line unchanged, where JSON's quotes wouldn't.
        let hex = fitted(handoff)
            .to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        options.extend(["--handoff".to_string(), hex]);
    }
    options
}

fn remember(
    child: &Child,
    root: &Path,
    id: &str,
    port: u16,
    output: std::sync::Arc<std::sync::Mutex<Output>>,
) {
    STARTED.lock().unwrap().push(Started {
        pid: child.id(),
        root: root.to_path_buf(),
        id: id.to_string(),
        port,
        at: Instant::now(),
        output,
    });
}

/// Forgets the server `pid`, returning its port when the app started it.
fn forget(pid: u32) -> Option<u16> {
    let mut started = STARTED.lock().unwrap();
    let at = started.iter().position(|s| s.pid == pid)?;
    Some(started.remove(at).port)
}

fn take_handoff(root: &Path) -> Option<serde_json::Value> {
    let mut handoffs = HANDOFFS.lock().unwrap();
    let at = handoffs.iter().position(|(r, _)| r == root)?;
    Some(handoffs.remove(at).1)
}

/// Changes what the next server started in `root` is told.
fn update_handoff(root: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let mut handoffs = HANDOFFS.lock().unwrap();
    let at = match handoffs.iter().position(|(r, _)| r == root) {
        Some(at) => at,
        None => {
            handoffs.push((root.to_path_buf(), serde_json::json!({})));
            handoffs.len() - 1
        }
    };
    change(&mut handoffs[at].1);
}

/// Keeps how `child`, a server the app started in `root`, ended, for the next
/// server started there to log.
pub(crate) fn hand_over(root: &Path, child: &Child, reason: &str) {
    let ended = STARTED
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.pid == child.id())
        .map(|s| {
            let output = s.output.lock().unwrap().last();
            (s.id.clone(), s.at.elapsed().as_secs(), output)
        });
    let Some((id, ran, output)) = ended else {
        return;
    };
    update_handoff(root, |h| {
        h["server"] = serde_json::json!(id);
        h["reason"] = serde_json::json!(reason.chars().take(LINE_LIMIT).collect::<String>());
        h["ranSeconds"] = serde_json::json!(ran);
        h["output"] = serde_json::json!(output);
    });
}

/// Sends an error the app met in `root` to that workspace's server, or keeps
/// it for the next one started there.
pub(crate) fn report(root: &Path, message: &str) {
    let message: String = message.chars().take(LINE_LIMIT).collect();
    let port = STARTED
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|s| s.root == root)
        .map(|s| s.port);
    let body = serde_json::json!({ "message": message }).to_string();
    if port.is_some_and(|p| http_request(p, "POST", "/app/error", &body, STOP_WAIT) == Some(200)) {
        return;
    }
    update_handoff(root, |h| {
        if !h["errors"].is_array() {
            h["errors"] = serde_json::json!([]);
        }
        let errors = h["errors"].as_array_mut().unwrap();
        errors.push(serde_json::json!(message));
        if errors.len() > OUTPUT_LINES {
            errors.remove(0);
        }
    });
}

/// Sends one request to the server on `port`; the status it answers.
fn http_request(port: u16, method: &str, path: &str, body: &str, timeout: Duration) -> Option<u16> {
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), timeout).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    let req = format!(
        "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut head = [0u8; 12];
    s.write_all(req.as_bytes()).ok()?;
    s.read_exact(&mut head).ok()?;
    std::str::from_utf8(&head[9..12]).ok()?.parse().ok()
}

/// Whether `child` ends within `wait`.
fn ended_within(child: &mut Child, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Asks the server on `port` to stop, saying why; whether `child` then ended,
/// having logged its stop.
fn asked_to_stop(child: &mut Child, port: u16, reason: &str) -> bool {
    let body = serde_json::json!({ "reason": reason }).to_string();
    http_request(port, "POST", "/app/stop", &body, STOP_WAIT) == Some(200)
        && ended_within(child, LOGGING_WAIT)
}

#[test]
fn output_keeps_the_last_lines_and_the_unfinished_one() {
    let mut out = Output::default();
    for n in 0..25 {
        out.add(format!("line {n}\n").as_bytes());
    }
    out.add(b"thread 'main' has overfl");
    out.add(b"owed its stack");
    let last = out.last();
    assert_eq!(last.len(), OUTPUT_LINES + 1);
    assert_eq!(last[0], "line 5");
    assert_eq!(last[OUTPUT_LINES], "thread 'main' has overflowed its stack");
}

#[test]
fn a_replaced_servers_end_is_handed_to_the_next_start_once() {
    let root = Path::new("/work/handoff");
    let mut child = Command::new("sleep").arg("30").spawn().unwrap();
    let output = std::sync::Arc::new(std::sync::Mutex::new(Output::default()));
    output
        .lock()
        .unwrap()
        .add(b"fatal runtime error: stack overflow\n");
    remember(&child, root, "a", 0, output);
    hand_over(
        root,
        &child,
        "the app replaced it after it exited (signal: 6)",
    );
    forget(child.id());
    let _ = child.kill();
    let _ = child.wait();
    let handoff = take_handoff(root).unwrap();
    assert_eq!(handoff["server"], "a");
    assert_eq!(
        handoff["reason"],
        "the app replaced it after it exited (signal: 6)"
    );
    assert_eq!(
        handoff["output"],
        serde_json::json!(["fatal runtime error: stack overflow"])
    );
    assert!(handoff["ranSeconds"].is_u64(), "{handoff}");
    assert_eq!(
        take_handoff(root),
        None,
        "a later start isn't given the same end"
    );
}

#[test]
fn the_handoff_reaches_serve_as_hex() {
    let handoff = serde_json::json!({"server": "a", "reason": "its window was closed"});
    let options = serve_options("b", Some(&handoff));
    assert_eq!(options[..3], ["--start-id", "b", "--handoff"]);
    let hex = &options[3];
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        handoff
    );
    assert_eq!(serve_options("b", None), ["--start-id", "b"]);
}

#[test]
fn an_error_with_no_server_waits_for_the_next_start() {
    let root = Path::new("/work/report");
    report(root, "replacing the server: no solace");
    assert_eq!(
        take_handoff(root).unwrap()["errors"],
        serde_json::json!(["replacing the server: no solace"])
    );
}

#[test]
fn stopping_a_started_server_tells_it_why() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = vec![0u8; 1024];
        let n = stream.read(&mut request).unwrap();
        let _ = stream.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n");
        String::from_utf8_lossy(&request[..n]).to_string()
    });
    let child = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = child.id() as i32;
    remember(
        &child,
        Path::new("/work/stop-why"),
        "a",
        port,
        Default::default(),
    );
    stop(Some(child), "its window was closed");
    let request = asked.join().unwrap();
    assert!(request.starts_with("POST /app/stop "), "{request}");
    assert!(
        request.ends_with(r#"{"reason":"its window was closed"}"#),
        "{request}"
    );
    // SAFETY: `pid` was this test's own child, now reaped by `stop`.
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
}

impl Output {
    /// Adds a chunk of output; an unfinished line waits for its end.
    fn add(&mut self, chunk: &[u8]) {
        self.partial.push_str(&String::from_utf8_lossy(chunk));
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            self.keep(&line);
        }
        if self.partial.len() > LINE_LIMIT * 4 {
            let line = std::mem::take(&mut self.partial);
            self.keep(&line);
        }
    }

    fn keep(&mut self, line: &str) {
        self.lines
            .push_back(line.trim_end().chars().take(LINE_LIMIT).collect());
        if self.lines.len() > OUTPUT_LINES {
            self.lines.pop_front();
        }
    }

    /// The lines kept, the unfinished one last.
    fn last(&self) -> Vec<String> {
        let partial = Some(self.partial.trim_end())
            .filter(|p| !p.is_empty())
            .map(|p| p.chars().take(LINE_LIMIT).collect());
        self.lines.iter().cloned().chain(partial).collect()
    }
}

/// The most bytes of JSON a handoff takes on the command line: in hex it stays
/// well under Windows' 32,767-character command line and Linux's 128 KB argument.
const HANDOFF_LIMIT: usize = 8 * 1024;

/// How long a server that agreed to stop has to log its stop and end.
const LOGGING_WAIT: Duration = Duration::from_secs(2);

/// `handoff` within `HANDOFF_LIMIT`: its oldest errors, then its oldest output
/// lines, are dropped until it fits.
fn fitted(handoff: &serde_json::Value) -> serde_json::Value {
    let mut fitted = handoff.clone();
    while fitted.to_string().len() > HANDOFF_LIMIT {
        let trimmable = ["errors", "output"]
            .into_iter()
            .find(|k| fitted[*k].as_array().is_some_and(|a| !a.is_empty()));
        match trimmable {
            Some(k) => {
                fitted[k].as_array_mut().unwrap().remove(0);
            }
            None => {
                return serde_json::json!({ "server": handoff["server"], "reason": handoff["reason"] });
            }
        }
    }
    fitted
}

#[test]
fn a_large_handoff_fits_the_command_line() {
    let handoff = serde_json::json!({
        "server": "a",
        "reason": "the app replaced it after it exited (signal: 11)",
        "output": vec!["é".repeat(LINE_LIMIT); OUTPUT_LINES + 1],
        "errors": vec!["x".repeat(10_000); OUTPUT_LINES],
    });
    let options = serve_options("b", Some(&handoff));
    assert!(
        options[3].len() <= 2 * HANDOFF_LIMIT,
        "{}",
        options[3].len()
    );
    let kept = fitted(&handoff);
    assert_eq!(kept["server"], "a");
    assert_eq!(kept["reason"], handoff["reason"]);
    let output = kept["output"].as_array().unwrap();
    assert_eq!(
        output.last(),
        handoff["output"].as_array().unwrap().last(),
        "the newest lines stay"
    );
}

#[test]
fn a_failed_start_keeps_a_handoff_that_fits() {
    let root = Path::new("/work/no-such-folder-for-a-start");
    update_handoff(root, |h| {
        h["server"] = serde_json::json!("a");
        h["output"] = serde_json::json!(vec!["é".repeat(LINE_LIMIT); OUTPUT_LINES + 1]);
    });
    for _ in 0..3 {
        assert!(start_server(root, 0).is_err());
        report(root, &"no solace ".repeat(1_000));
    }
    let kept = take_handoff(root).unwrap();
    assert!(fitted(&kept).to_string().len() <= HANDOFF_LIMIT);
    assert!(
        kept.to_string().len() <= HANDOFF_LIMIT + OUTPUT_LINES * LINE_LIMIT * 4,
        "{}",
        kept.to_string().len()
    );
    assert!(
        kept["errors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.as_str().unwrap().chars().count() <= LINE_LIMIT)
    );
    assert_eq!(kept["server"], "a");
}
