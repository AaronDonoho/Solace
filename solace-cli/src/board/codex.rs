//! A conversation with `codex app-server`: JSON-RPC over its stdio, with one
//! deadline for all of it. It answers what Codex knows without a model call.
use crate::board::setup::on_path;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};



pub(super) struct AppServer {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    deadline: Instant,
    asked: u64,
}

impl Drop for AppServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl AppServer {
    /// None when Codex isn't installed or doesn't answer; `time` is for the
    /// whole conversation, not each answer.
    pub(super) fn open(time: Duration) -> Option<AppServer> {
        if !on_path("codex") {
            return None;
        }
        let mut codex = Command::new("codex");
        codex.arg("app-server");
        AppServer::start(codex, time)
    }

    pub(super) fn start(mut program: Command, time: Duration) -> Option<AppServer> {
        let deadline = Instant::now() + time;
        let mut child = program.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return None;
        };
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut server = AppServer { child, stdin, lines, deadline, asked: 0 };
        server.ask("initialize", Some(json!({"clientInfo":{"name":"solace","version":"1"}})))?;
        server.send(&json!({"jsonrpc":"2.0","method":"initialized"}))?;
        Some(server)
    }

    /// The result of `method`; none for an error or no answer by the deadline.
    pub(super) fn ask(&mut self, method: &str, params: Option<Value>) -> Option<Value> {
        self.asked += 1;
        let mut request = json!({"jsonrpc":"2.0","id":self.asked,"method":method});
        if let Some(params) = params {
            request["params"] = params;
        }
        self.send(&request)?;
        loop {
            let line = self.lines.recv_timeout(self.deadline.checked_duration_since(Instant::now())?).ok()?;
            if let Ok(answer) = serde_json::from_str::<Value>(&line)
                && answer["id"] == self.asked
            {
                return answer.get("result").cloned();
            }
        }
    }

    fn send(&mut self, message: &Value) -> Option<()> {
        writeln!(self.stdin, "{message}").ok()?;
        self.stdin.flush().ok()
    }
}
