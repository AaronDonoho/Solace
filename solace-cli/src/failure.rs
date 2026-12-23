//! A command's failure and result type, shared by every command.

/// A command's failure: its message and exit code (1 diagnostics, 2 usage, or
/// `FAULT`, which a failure built from another one keeps by keeping its code).
#[derive(Debug)]
pub(crate) struct Failure(pub(crate) String, pub(crate) i32);

pub(crate) type Out = Result<String, Failure>;

pub(crate) fn fail<T>(msg: impl Into<String>) -> Result<T, Failure> {
    Err(Failure(msg.into(), 1))
}

pub(crate) fn usage<T>(msg: impl Into<String>) -> Result<T, Failure> {
    Err(Failure(format!("{}\n\nRun `solace help` for usage.", msg.into()), 2))
}

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        fault(format!("store error: {e}"), e.to_string())
    }
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        fault(format!("io error: {e}"), e.to_string())
    }
}

/// The code of a failure of Solace itself, such as a file or database it
/// couldn't read. Outside Solace it is exit code 1 (`Failure::exit`).
pub(crate) const FAULT: i32 = 6;

thread_local! {
    /// This thread's last fault: its message, and its cause for the error log.
    static LAST_FAULT: std::cell::RefCell<Option<(String, String)>> = const { std::cell::RefCell::new(None) };
}

/// A failure of Solace itself. `cause` goes to the error log, so it never
/// quotes a file's text.
pub(crate) fn fault(message: impl Into<String>, cause: impl Into<String>) -> Failure {
    let message = message.into();
    LAST_FAULT.set(Some((message.clone(), cause.into())));
    Failure(message, FAULT)
}

impl From<serde_json::Error> for Failure {
    fn from(e: serde_json::Error) -> Self {
        fault(e.to_string(), format!("invalid JSON at line {} column {}", e.line(), e.column()))
    }
}

impl Failure {
    /// The exit code to show.
    pub(crate) fn exit(&self) -> i32 {
        if self.1 == FAULT { 1 } else { self.1 }
    }

    /// The cause of the fault this failure reports, when it began on this thread.
    pub(crate) fn cause(&self) -> Option<String> {
        LAST_FAULT.with_borrow(|f| f.as_ref().filter(|(message, _)| self.0.contains(message)).map(|(_, cause)| cause.clone()))
    }
}

/// The failure of using a path the caller named: a path that can't be a file
/// is the caller's mistake, and any other error is a fault.
pub(crate) fn named_path_failure(e: std::io::Error) -> Failure {
    use std::io::ErrorKind::{AlreadyExists, InvalidFilename, InvalidInput, IsADirectory, NotADirectory};
    let mistake = matches!(e.kind(), AlreadyExists | InvalidFilename | InvalidInput | IsADirectory | NotADirectory);
    let failure = Failure::from(e);
    if mistake { Failure(failure.0, 1) } else { failure }
}
