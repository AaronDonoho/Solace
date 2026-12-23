//! Errors in Solace's own pages (D-266): a script error, or a request that
//! got no reply, as the shell sends them. Their text is untrusted, so it is
//! cut short and only so many reports a minute are taken.

use crate::error_log::{self, Entry, Severity};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};



/// The most reports taken in a minute.
const PER_MINUTE: usize = 20;

static TAKEN: Mutex<Vec<Instant>> = Mutex::new(Vec::new());

/// Logs page error `body` unless too many came in the last minute; whether it was taken.
pub(crate) fn record(body: &Value) -> bool {
    if !take(&mut TAKEN.lock().unwrap_or_else(|e| e.into_inner()), Instant::now(), PER_MINUTE) {
        return false;
    }
    let text = |key: &str| body[key].as_str().map(crate::board::stops::clip);
    let entry = Entry {
        function: "page",
        message: text("message").unwrap_or_default(),
        cause: text("where"),
        action: text("kind"),
        ..Entry::default()
    };
    error_log::log(Severity::Error, entry);
    true
}

/// Counts a report at `now` among those of the last minute; false when
/// there are already `most`.
pub(super) fn take(taken: &mut Vec<Instant>, now: Instant, most: usize) -> bool {
    taken.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
    if taken.len() >= most {
        return false;
    }
    taken.push(now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reports past the minute's limit are refused until the oldest is a minute old.
    #[test]
    fn only_so_many_reports_a_minute_are_taken() {
        let start = Instant::now();
        let mut taken = vec![];
        assert!((0..PER_MINUTE).all(|_| take(&mut taken, start, PER_MINUTE)));
        assert!(!take(&mut taken, start + Duration::from_secs(59), PER_MINUTE));
        assert!(take(&mut taken, start + Duration::from_secs(60), PER_MINUTE));
    }
}
