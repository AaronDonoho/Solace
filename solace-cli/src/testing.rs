//! Fixtures for every module's tests.
use super::*;

use serde_json::Value;
use serde_json::json;
use std::env;
/// A folder for one test, deleted when the test ends, passed or failed.
pub(crate) struct Scratch(pub PathBuf);
impl Scratch {
    pub(crate) fn new() -> Scratch {
        let dir = env::temp_dir().join(format!("solace-test-{}", unique_id()));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    /// Writes `files` (path, text) into the folder.
    pub(crate) fn with(self, files: &[(&str, &str)]) -> Scratch {
        for (path, text) in files {
            let p = self.0.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        self
    }
    /// Gleam's packages and compiled dependencies, so `gleam test` runs
    /// without downloading anything: the bench pilot's.
    pub(crate) fn with_packages(self) -> Scratch {
        let pilot = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bench/pilot-large");
        for f in ["manifest.toml", "test/pilot_test.gleam"] {
            fs::create_dir_all(self.0.join(f).parent().unwrap()).unwrap();
            fs::copy(pilot.join(f), self.0.join(f)).unwrap();
        }
        let name = fs::read_to_string(self.0.join("gleam.toml")).map(|_| workspace::name(&self.0)).unwrap_or_else(|_| "app".into());
        fs::write(self.0.join("gleam.toml"), fs::read_to_string(pilot.join("gleam.toml")).unwrap().replace("pilot_large", &name)).unwrap();
        migrate::copy_tree(&pilot.join("build"), &self.0.join("build"), &|_| false).unwrap();
        self
    }
    /// The folder's Gleam project, read into a new store.
    pub(crate) fn import(self) -> Project {
        if !self.0.join("gleam.toml").exists() {
            fs::write(self.0.join("gleam.toml"), "name = \"app\"\nversion = \"1.0.0\"\n").unwrap();
        }
        import(&self.0).unwrap();
        Project { store: Store::at(&self.0).unwrap(), _dir: self }
    }
}
impl std::ops::Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A store and its folder, deleted together.
pub(crate) struct Project {
    pub(crate) store: Store,
    _dir: Scratch,
}
impl std::ops::Deref for Project {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.store
    }
}

/// A Gleam project of `files` (path, text), named `app`, in a store.
pub(crate) fn project(files: &[(&str, &str)]) -> Project {
    Scratch::new().with(files).import()
}

/// A Cargo package's manifest, for a test project.
pub(crate) const CARGO: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

/// A Rust project whose `src/lib.rs` is `lib`, read into a new store.
pub(crate) fn rust_project(lib: &str) -> (Scratch, Store) {
    let root = Scratch::new().with(&[("Cargo.toml", CARGO), ("src/lib.rs", lib)]);
    import(&root).unwrap();
    let store = Store::at(&root).unwrap();
    (root, store)
}

/// Leaves message `m` in the root's task inbox under `id`, as a sender would.
pub(crate) fn inbox_file(root: &Path, id: &str, mut m: Value) {
    let dir = board::store_dir(root).join("inbox");
    fs::create_dir_all(&dir).unwrap();
    m["id"] = json!(id);
    // written aside and renamed, as senders do, so a running server never reads half of it
    let part = dir.join(format!("{id}.json.tmp"));
    fs::write(&part, m.to_string()).unwrap();
    fs::rename(&part, dir.join(format!("{id}.json"))).unwrap();
}

/// The repair copy a reply says it kept, as a path under the project root.
pub(crate) fn kept_copy(root: &std::path::Path, reply: &str) -> std::path::PathBuf {
    let kept = reply
        .split("kept at ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("no kept copy in reply: {reply}"));
    root.join(kept.trim_end_matches(|c: char| c == '.' || c == ','))
}

/// The span the next Rust parse gets. On a thread whose span table is clear,
/// proc-macro2 starts at byte 1, so `x` spans `bytes(1..2)`.
pub(crate) fn rust_span_start() -> String {
    let ident: syn::Ident = syn::parse_str("x").expect("x is an identifier");
    format!("{:?}", ident.span())
}

/// Runs `f` on a computer Solace has a download for, with its own Gleam and
/// Erlang not installed and another `gleam` and `erl` on `PATH`: what `f`
/// returns, and whether either of those ran.
pub(crate) fn with_tools_elsewhere<T>(f: impl FnOnce() -> T) -> (T, bool) {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new();
    let other = dir.join("other");
    fs::create_dir_all(&other).unwrap();
    let ran = dir.join("ran");
    for program in ["gleam", "erl"] {
        let path = other.join(program);
        fs::write(&path, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = crate::language::with_tool_path(&[other], || {
        crate::tools::with_folder(&dir.join("tools"), || crate::tools::with_system(Some("x86_64-linux-gnu"), f))
    });
    (out, ran.exists())
}

/// What the agent's file command `args`, with `text` as its input, replies in
/// the project `s` with settings `v`.
pub(crate) fn dispatch(s: &Store, v: &toml::Value, args: &[&str], text: &str) -> Out {
    crate::lockdown::dispatch(s, v, args, &mut || Ok(text.into()), None, 10_000).unwrap()
}

/// Writes `script` as a program at `path`, ready to run. A child process writes
/// it: a file this process held open for writing could be inherited by another
/// test's new process, and Linux refuses to run a file open for writing.
pub(crate) fn write_program(path: &Path, script: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let status = std::process::Command::new("sh")
        .args(["-c", "printf %s \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .arg(script)
        .status()
        .unwrap();
    assert!(status.success(), "could not write {}", path.display());
}

/// A Gleam project whose `main` and test call a NIF that can't load.
pub(crate) fn nif_project() -> Project {
    project(&[
        ("src/app.gleam", "@external(erlang, \"app_nif\", \"hello\")\npub fn hello() -> Int\n\npub fn main() {\n  hello()\n}\n"),
        (
            "src/app_nif.erl",
            "-module(app_nif).\n-export([hello/0]).\n-on_load(init/0).\ninit() -> erlang:load_nif(\"/nonexistent/solace_nif\", 0).\nhello() -> erlang:nif_error(not_loaded).\n",
        ),
        ("test/app_test.gleam", "import app\n\npub fn main() {\n  assert app.hello() == 1\n}\n"),
    ])
}
