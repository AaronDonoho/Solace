//! Strategy and design conversations after a server restart: the agents the
//! previous server left are stopped, and each conversation goes on with a fresh one.

use crate::failure::Failure;
use crate::lockdown::commands::kill_process_group;
use crate::tasks;
use std::fs;
use std::path::Path;
#[cfg(test)]
#[path = "restart_tests.rs"]
mod tests;
/// Takes over the workspace runs a previous server left going, and gives each
/// conversation that stays open its agent, or its wait for the human. `why`
/// is why the previous server stopped, when known.
pub(super) fn resume_conversations(top: &Path, why: Option<&str>) -> Result<(), Failure> {
    let conversations = tasks::strategy_runs(top).into_iter().chain(tasks::strategy::design_runs(top));
    for run in conversations.filter(|r| r["state"] != "ended") {
        stop_leftover_agent(top, run["id"].as_str().unwrap_or(""));
    }
    for run in tasks::strategy::recover_runs(top, why)? {
        let retry = run["state"] == "running";
        if !retry {
            super::run_log::kept_open(&run);
        }
        super::strategy::resume_conversation(top.to_path_buf(), &run, retry);
    }
    Ok(())
}

/// Stops what is left of run `rid`'s agent where `/proc` can identify it.
/// Elsewhere it is only refused, by its session.
fn stop_leftover_agent(top: &Path, rid: &str) {
    let Ok(entries) = fs::read_dir("/proc") else { return };
    let own = std::process::id();
    let pids = entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
    for pid in pids.filter(|pid| *pid != own && runs_agent(*pid, top, rid)) {
        kill_process_group(pid);
    }
}

/// Whether process `pid` belongs to run `rid`'s agent in `top`. A copied folder
/// has the same run ids, so the process must work in `top`, or be this
/// process's own child: a migration step restarts the server in another folder.
fn runs_agent(pid: u32, top: &Path, rid: &str) -> bool {
    let process = Path::new("/proc").join(pid.to_string());
    let named = format!("SOLACE_RUN={rid}");
    if !fs::read(process.join("environ")).is_ok_and(|env| env.split(|b| *b == 0).any(|v| v == named.as_bytes())) {
        return false;
    }
    let here = fs::canonicalize(top).is_ok_and(|top| fs::read_link(process.join("cwd")).is_ok_and(|cwd| cwd == top));
    let parent = format!("PPid:\t{}", std::process::id());
    here || fs::read_to_string(process.join("status")).is_ok_and(|status| status.lines().any(|l| l == parent))
}
