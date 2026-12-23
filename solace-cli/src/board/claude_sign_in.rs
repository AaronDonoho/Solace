//! The human's Claude Code sign-in in a run's own folder (D-267). Claude Code
//! keeps and renews it in the human's own store. The run's folder links to it
//! for a Claude Code that doesn't know the store setting: that one replaces
//! the link with a private copy when it renews, and the copy may then hold the
//! only sign-in that still works.

use crate::board::agents;
use crate::board::run_log;
use crate::failure::Failure;
use crate::jsonx;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};



/// The variable naming the folder Claude Code keeps its sign-in in, apart
/// from `CLAUDE_CONFIG_DIR`. Empty means its default folder.
pub(super) const STORE: &str = "CLAUDE_SECURESTORAGE_CONFIG_DIR";

const FILE: &str = ".credentials.json";

/// The human's own sign-in store, as `STORE` names it.
pub(super) fn store() -> OsString {
    store_from(env::var_os(STORE), env::var_os("CLAUDE_CONFIG_DIR"))
}

/// The path is passed on as written: on macOS another spelling of the same
/// folder is another keychain entry.
fn store_from(store: Option<OsString>, config: Option<OsString>) -> OsString {
    store.or(config).unwrap_or_default()
}

/// The human's sign-in file in `store`.
fn file_in(store: OsString, home: Option<OsString>) -> PathBuf {
    let folder = if store.is_empty() { PathBuf::from(home.unwrap_or_default()).join(".claude") } else { PathBuf::from(store) };
    folder.join(FILE)
}

fn human_file() -> PathBuf {
    file_in(store(), env::var_os("HOME"))
}

/// When the sign-in in `file` expires (ms); none when it can't sign in. A
/// failed renewal empties the tokens, so a file's age says nothing.
fn usable_until(file: &Path) -> Option<u64> {
    let f = jsonx::read_opt(file)?;
    let sign_in = &f["claudeAiOauth"];
    let holds_token = sign_in["accessToken"].as_str().is_some_and(|t| !t.is_empty());
    let expired = (agents::kind("claude")?.expired)(&f, crate::now() * 1000);
    if holds_token && !expired { sign_in["expiresAt"].as_u64() } else { None }
}

/// Whether run folder `dir` holds a private copy newer than the human's
/// sign-in, logged for run `rid`; none when it holds no private copy.
fn newer_copy(dir: &Path, task: Option<&str>, rid: &str) -> Option<bool> {
    let copy = dir.join(FILE);
    fs::symlink_metadata(&copy).ok().filter(|m| m.is_file())?;
    let newer = usable_until(&copy) > usable_until(&human_file());
    run_log::private_sign_in(task, rid, newer);
    Some(newer)
}

/// Links run folder `dir` to the human's sign-in file, unless it holds a
/// newer private copy.
pub(super) fn link(dir: &Path, task: Option<&str>, rid: &str) -> Result<(), Failure> {
    let (file, link) = (human_file(), dir.join(FILE));
    let newer = newer_copy(dir, task, rid) == Some(true);
    if !newer && file.exists() && !fs::read_link(&link).is_ok_and(|t| t == file) {
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(file, link)?;
    }
    Ok(())
}

/// Removes run folder `dir`, all but a private sign-in newer than the human's.
pub(super) fn remove_run_folder(dir: &Path, task: Option<&str>, rid: &str) -> Result<(), Failure> {
    if newer_copy(dir, task, rid) != Some(true) {
        return Ok(fs::remove_dir_all(dir)?);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() == FILE {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_is_the_one_the_human_uses() {
        let folder = |store: Option<&str>, config: Option<&str>| {
            let store = store_from(store.map(Into::into), config.map(Into::into));
            (store.clone().into_string().unwrap(), file_in(store, Some("/home/me".into())))
        };
        let default = PathBuf::from("/home/me/.claude/.credentials.json");
        assert_eq!(folder(None, None), (String::new(), default.clone()));
        assert_eq!(folder(None, Some("/work")), ("/work".into(), "/work/.credentials.json".into()));
        assert_eq!(folder(Some("/kept"), Some("/work")), ("/kept".into(), "/kept/.credentials.json".into()));
        assert_eq!(folder(Some(""), Some("/work")), (String::new(), default));
    }
}
