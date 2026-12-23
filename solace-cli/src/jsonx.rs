//! JSON plumbing: the bytes a JSON file holds, and reading and writing it whole.

use crate::failure::Failure;
use crate::fsx;
use serde_json::Value;
use std::fs;
use std::path::Path;

#[cfg(test)]
#[path = "jsonx_tests.rs"]
mod tests;

/// Bytes stored in JSON as an array of numbers.
pub(crate) fn bytes(a: &[Value]) -> Vec<u8> {
    a.iter().map(|b| b.as_u64().unwrap_or(0) as u8).collect()
}

/// The JSON at `path`; a read or parse failure is a `Failure` at code 1.
pub(crate) fn read(path: &Path) -> Result<Value, Failure> {
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// The JSON at `path`, or `None` when it is missing or invalid.
pub(crate) fn read_opt(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Writes `v` to `path` whole, without syncing it to disk.
pub(crate) fn write(path: &Path, v: &Value) -> Result<(), Failure> {
    fsx::write_atomic(path, serde_json::to_vec(v).unwrap())
}

/// Writes `v` to `path` as pretty JSON, without syncing it to disk.
pub(crate) fn write_pretty(path: &Path, v: &Value) -> Result<(), Failure> {
    fsx::write_atomic(path, serde_json::to_vec_pretty(v).unwrap())
}

/// Writes `<dir>/<name>` as pretty JSON, synced to disk and renamed into place.
pub(crate) fn replace_pretty(dir: &Path, name: &str, v: &Value) -> Result<(), Failure> {
    fsx::replace_bytes(dir, name, &serde_json::to_vec_pretty(v).unwrap())
}

/// How long `retry_read` keeps trying.
pub(crate) const READ_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// Runs `read` again while it fails, for up to `READ_RETRY`, then gives its last
/// error. It sleeps between tries, so the task server's thread must not call it.
pub(crate) fn retry_read<T>(mut read: impl FnMut() -> Result<T, Failure>) -> Result<T, Failure> {
    const STEP: std::time::Duration = std::time::Duration::from_millis(50);
    let started = std::time::Instant::now();
    loop {
        match read() {
            Err(_) if started.elapsed() < READ_RETRY => std::thread::sleep(STEP),
            other => return other,
        }
    }
}

/// The JSON at `path`, or `None` only when there is no file: one that can't be
/// read or isn't JSON is an error.
pub(crate) fn read_existing(path: &Path) -> Result<Option<Value>, Failure> {
    match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
    }
}

/// What `look` finds, looked for a few times while it finds nothing: a file just
/// renamed into place can be missing for a moment. It takes at most 200 ms, so
/// unlike `retry_read` the task server's thread may call it.
pub(crate) fn look_again<T>(mut look: impl FnMut() -> Result<Option<T>, Failure>) -> Result<Option<T>, Failure> {
    for _ in 0..4 {
        if let Some(found) = look()? {
            return Ok(Some(found));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    look()
}
