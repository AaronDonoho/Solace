use super::stop_leftover_agent;
use crate::testing::Scratch;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};

/// A process of run `rid` working in `dir`, started by a process that is gone.
fn orphan(dir: &Path, rid: &str) -> u32 {
    let out = Command::new("sh")
        .args(["-c", "sleep 45 >/dev/null 2>&1 & echo $!"])
        .current_dir(dir)
        .env("SOLACE_RUN", rid)
        .process_group(0)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().parse().unwrap()
}

fn child(dir: &Path, rid: &str) -> Child {
    Command::new("sleep").arg("45").current_dir(dir).env("SOLACE_RUN", rid).process_group(0).spawn().unwrap()
}

/// Whether `pid` still runs; a killed process no one has reaped does not.
fn runs(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

#[cfg(target_os = "linux")]
#[test]
fn only_the_runs_own_leftover_agent_is_stopped() {
    let (top, elsewhere) = (Scratch::new(), Scratch::new());
    let (left, copied) = (orphan(&top, "left"), orphan(&elsewhere, "left"));
    let mut moved = child(&elsewhere, "left");
    let mut other = child(&top, "other");
    stop_leftover_agent(&top, "left");
    let stopped = moved.wait().unwrap();
    for _ in 0..100 {
        if !runs(left) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let kept = (runs(copied), other.try_wait().unwrap().is_none());
    let left_runs = runs(left);
    crate::lockdown::commands::kill_process_group(copied);
    crate::lockdown::commands::kill_group(&mut other);
    assert!(!left_runs && !stopped.success(), "the run's agents are stopped");
    assert_eq!(kept, (true, true), "a copied folder's agent and another run's agent go on");
}
