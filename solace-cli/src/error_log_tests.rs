use super::*;
use crate::testing::Scratch;
use proc_macro2::TokenTree;
use serde_json::json;

/// The entries of `severity` the log in `dir` holds, each parsed whole.
fn entries(dir: &Path, severity: Severity) -> Vec<Value> {
    fs::read_to_string(path(dir, severity))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("a partial entry {l:?}: {e}")))
        .collect()
}

fn padded(message: String) -> Entry {
    Entry { function: "error_log.tests", message: format!("{message} {}", "x".repeat(600)), ..Entry::default() }
}

#[test]
fn a_printed_error_leaves_one_entry_with_its_fields() {
    let p = Scratch::new().with(&[
        (".solace/store.db", ""),
        ("Cargo.toml", "[package]\nname = \"p\"\nversion = \"1.2.3\"\n"),
        (".solace/tasks/t1.json", "{\"id\": \"t1\", \"runs\": [{\"id\": \"r1\", \"kind\": \"work\", \"model\": \"fake\"}]}"),
        ("system.toml", "[[models]]\nid=\"fake\"\nlabel=\"Fake\"\nagent=\"codex\"\nrun=[\"fake\"]\n"),
    ]);
    let dir = p.join("log");
    crate::board::setup::with_config(&p.join("system.toml"), || {
        crate::cli::with_root(&p, || {
            crate::board::runs::with_context("t1", "r1", || {
                with_log(&dir, || error("board::agents.refresh", "could not record the agent's models", Some(&"the disk is full")))
            })
        })
    });
    let found = entries(&dir, Severity::Error);
    assert_eq!(found.len(), 1, "{found:?}");
    let e = &found[0];
    for (key, value) in [
        ("severity", "error"),
        ("function", "board::agents.refresh"),
        ("message", "could not record the agent's models"),
        ("cause", "the disk is full"),
        ("version", env!("CARGO_PKG_VERSION")),
        ("os", std::env::consts::OS),
        ("program", "cli"),
        ("projectVersion", "1.2.3"),
        ("project", "."),
        ("task", "t1"),
        ("run", "r1"),
        ("runKind", "work"),
        ("model", "fake"),
        ("agent", "codex"),
    ] {
        assert_eq!(e[key], value, "{key} in {e}");
    }
    assert!(e["workspace"].is_string() && chrono::DateTime::parse_from_rfc3339(e["time"].as_str().unwrap()).is_ok(), "{e}");
    assert!(e.get("count").is_none() && e.get("code").is_none() && e.get("crash").is_none(), "{e}");
}

#[test]
fn a_crash_leaves_its_message_place_and_stack_trace() {
    log_crashes();
    let root = Scratch::new();
    let dir = root.join("log");
    let caught = with_log(&dir, || std::panic::catch_unwind(|| panic!("the board fell over")));
    assert!(caught.is_err());
    let found = entries(&dir, Severity::Error);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["message"], "the board fell over");
    assert!(found[0]["crash"]["place"].as_str().is_some_and(|p| p.contains("error_log_tests.rs")), "{}", found[0]);
    assert!(found[0]["crash"]["backtrace"].as_str().is_some_and(|t| !t.is_empty()), "{}", found[0]);
}

#[test]
fn many_writers_at_once_leave_whole_entries_within_the_limit() {
    let root = Scratch::new();
    let dir = root.join("log");
    std::thread::scope(|s| {
        for writer in 0..8 {
            let dir = &dir;
            s.spawn(move || with_log(dir, || (0..300).for_each(|n| log(Severity::Error, padded(format!("writer {writer} entry {n}"))))));
        }
    });
    with_log(&dir, || log(Severity::Error, padded("the entry after the writers".into())));
    let found = entries(&dir, Severity::Error);
    assert!(fs::metadata(path(&dir, Severity::Error)).unwrap().len() <= LIMIT);
    assert!(found.len() > 100, "{}", found.len());
    assert!(found.last().unwrap()["message"].as_str().unwrap().starts_with("the entry after the writers"));
}

#[test]
fn events_never_push_errors_out() {
    let root = Scratch::new();
    let dir = root.join("log");
    with_log(&dir, || {
        log(Severity::Error, padded("the one error".into()));
        (0..2000).for_each(|n| log(Severity::Event, padded(format!("event {n}"))));
    });
    assert_eq!(entries(&dir, Severity::Error).len(), 1);
    assert!(fs::metadata(path(&dir, Severity::Event)).unwrap().len() <= LIMIT);
    assert!(entries(&dir, Severity::Event).last().unwrap()["message"].as_str().unwrap().starts_with("event 1999"));
}

#[test]
fn a_known_key_and_the_home_folder_never_reach_an_entry() {
    let key = "sk-test-0123456789abcdef";
    let root = Scratch::new().with(&[("keys.json", "{\"m1\": \"sk-test-0123456789abcdef\"}")]);
    let dir = root.join("log");
    let home = home().expect("a home folder");
    crate::board::setup::with_config(&root.join("config.toml"), || {
        with_log(&dir, || {
            error("error_log.tests", &format!("could not read {home}/projects/app"), Some(&format!("the key {key} was refused")))
        })
    });
    let text = fs::read_to_string(path(&dir, Severity::Error)).unwrap();
    assert!(!text.contains(key) && !text.contains(&home), "{text}");
    let e = &entries(&dir, Severity::Error)[0];
    assert_eq!((e["message"].clone(), e["cause"].clone()), (json!("could not read ~/projects/app"), json!("the key [key] was refused")));
}

#[test]
fn a_quickly_repeated_error_is_one_entry_with_its_count() {
    let root = Scratch::new();
    let dir = root.join("log");
    with_log(&dir, || (0..3).for_each(|_| log(Severity::Error, padded("an error that repeats quickly".into()))));
    assert_eq!(entries(&dir, Severity::Error).len(), 1);
    // As a program finishes, the repeats held are written with their count.
    take_held(&mut lock(&SEEN), |h| h.dir == dir).into_iter().for_each(write_repeats);
    let counts: Vec<Option<Value>> = entries(&dir, Severity::Error).iter().map(|e| e.get("count").cloned()).collect();
    assert_eq!(counts, [None, Some(json!(2))]);
}

#[test]
fn the_log_is_kept_beside_the_system_settings() {
    assert_eq!(folder_beside(Path::new("/home/a/.config/solace/config.toml")), Path::new("/home/a/.config/solace/log"));
}

/// The direct error prints in Rust `source`: `eprintln!`, `eprint!` and `io::stderr`.
fn direct_prints(source: &str) -> Vec<String> {
    let file = syn::parse_file(source).unwrap();
    let mut prints = Prints(vec![]);
    syn::visit::Visit::visit_file(&mut prints, &file);
    prints.0
}

struct Prints(Vec<String>);

impl<'ast> syn::visit::Visit<'ast> for Prints {
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if let Some(name) = m.path.segments.last().map(|s| s.ident.to_string())
            && ["eprintln", "eprint"].contains(&name.as_str())
        {
            self.0.push(name);
        }
        prints_in(m.tokens.clone(), &mut self.0);
        syn::visit::visit_macro(self, m);
    }

    fn visit_path(&mut self, p: &'ast syn::Path) {
        let names: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        if names.ends_with(&["io".to_string(), "stderr".to_string()]) {
            self.0.push("stderr".into());
        }
        syn::visit::visit_path(self, p);
    }
}

/// The direct prints inside a macro's tokens, which syn leaves unparsed.
fn prints_in(tokens: proc_macro2::TokenStream, out: &mut Vec<String>) {
    let mut before: Vec<String> = vec![];
    for token in tokens {
        match &token {
            TokenTree::Group(g) => prints_in(g.stream(), out),
            TokenTree::Ident(i) if ["eprintln", "eprint"].contains(&i.to_string().as_str()) => out.push(i.to_string()),
            TokenTree::Ident(i) if *i == "stderr" && before.ends_with(&["io".to_string(), ":".to_string(), ":".to_string()]) => {
                out.push("stderr".into())
            }
            _ => {}
        }
        before.push(token.to_string());
    }
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn a_direct_error_print_is_found() {
    let source = concat!(
        "fn f(out: Output) {\n",
        "    eprintln!(\"x\");\n",
        "    let _ = writeln!(std::io::stderr(), \"x\");\n",
        "    let _ = std::io::stderr();\n",
        "    let s = \"eprintln!\";\n",
        "    let e = format!(\"{:?}\", out.stderr);\n",
        "}\n",
    );
    assert_eq!(direct_prints(source), ["eprintln", "stderr", "stderr"]);
}

#[test]
fn errors_are_printed_only_through_the_error_log() {
    let mut files = vec![];
    rs_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let found: Vec<String> = files
        .iter()
        .filter(|f| !f.ends_with("error_log.rs"))
        .flat_map(|f| direct_prints(&fs::read_to_string(f).unwrap()).into_iter().map(move |p| format!("{}: {p}", f.display())))
        .collect();
    assert!(found.is_empty(), "print errors through `error_log::error`: {found:?}");
}

#[test]
fn repeats_end_once_their_quiet_time_has_passed() {
    let now = Instant::now();
    let held = |key: &str| Held {
        key: key.into(),
        dir: PathBuf::new(),
        severity: Severity::Error,
        line: json!({}),
        at: now,
        repeats: 0,
        last: None,
    };
    let mut seen = vec![];
    assert!(hold(&mut seen, held("a"), now).is_empty());
    assert!(repeated(&mut seen, "a", now + Duration::from_secs(1)));
    assert!(!repeated(&mut seen, "b", now));
    assert!(!repeated(&mut seen, "a", now + QUIET));
    let done = hold(&mut seen, held("b"), now + QUIET);
    assert_eq!(done.iter().map(|h| (h.key.as_str(), h.repeats)).collect::<Vec<_>>(), [("a", 1)]);
    assert_eq!(seen.iter().map(|h| h.key.as_str()).collect::<Vec<_>>(), ["b"]);
}

#[test]
fn looking_up_the_commit_writes_nothing_in_the_project() {
    let root = Scratch::new();
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    commit(&empty);
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
}

fn log_crashes() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(record_crashes);
}

#[test]
fn a_refused_command_leaves_no_entry() {
    let root = Scratch::new();
    let dir = root.join("log");
    let (out, failed) = with_log(&dir, || {
        crate::cli::batching::batch(&["inspect secret_fn"], 1000, &mut |_: &[String], _: usize| -> crate::failure::Out {
            Err(crate::Failure("E1001 unknown name: secret_fn".into(), 1))
        })
    });
    assert!(failed && out.contains("E1001 unknown name: secret_fn"), "{out}");
    for severity in [Severity::Error, Severity::Refused, Severity::Event] {
        assert!(!path(&dir, severity).exists());
    }
}

#[test]
fn a_crash_in_a_command_is_logged_without_the_code_it_quotes() {
    log_crashes();
    let root = Scratch::new();
    let dir = root.join("log");
    let (out, failed) = with_log(&dir, || {
        crate::cli::batching::batch(&["view app.one"], 1000, &mut |_: &[String], _: usize| -> crate::failure::Out {
            Ok(Err::<String, _>("private_code()".to_string()).unwrap())
        })
    });
    assert!(failed && out.contains("private_code"), "{out}");
    let found = entries(&dir, Severity::Error);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0]["message"].as_str().is_some_and(|m| m.starts_with("called `Result::unwrap()` on an `Err` value")), "{}", found[0]);
    assert!(found[0]["crash"]["place"].is_string() && found[0]["crash"]["backtrace"].is_string(), "{}", found[0]);
    assert!(!fs::read_to_string(path(&dir, Severity::Error)).unwrap().contains("private_code"));
    assert!(entries(&dir, Severity::Refused).is_empty());
}

#[test]
fn a_crash_message_stops_at_the_text_it_quotes() {
    let index = "index out of bounds: the len is 3 but the index is 5";
    assert_eq!(unquoted(index), index);
    assert_eq!(unquoted("it is inside 'é' of `é code`"), "it is inside…");
    assert_eq!(
        unquoted("called `Result::unwrap()` on an `Err` value: Error(\"code\")"),
        "called `Result::unwrap()` on an `Err` value: Error(…"
    );
}

#[test]
fn a_fault_a_command_recovers_from_leaves_no_entry() {
    let root = Scratch::new();
    let dir = root.join("log");
    let (_, failed) = with_log(&dir, || {
        crate::cli::batching::batch(&["view app.one"], 1000, &mut |_: &[String], _: usize| -> crate::failure::Out {
            assert!(crate::jsonx::read(&root.join("missing.json")).is_err());
            crate::failure::fail("E1001 unknown name: app.one")
        })
    });
    assert!(failed);
    assert!(entries(&dir, Severity::Error).is_empty());
}

#[test]
fn a_server_start_names_its_file_system() {
    let dir = crate::testing::Scratch::new();
    let events = with_log(&dir, || {
        log_start("a");
        logged(Severity::Event)
    });
    assert_eq!(events[0]["message"], "server started");
    assert_eq!(events[0]["fileSystem"].is_string(), cfg!(target_os = "linux"), "{events:?}");
}

#[test]
fn a_server_start_names_its_system_start() {
    let dir = crate::testing::Scratch::new();
    let events = with_log(&dir, || {
        log_start("a");
        log_start("b");
        logged(Severity::Event)
    });
    assert_eq!(events[0]["systemStart"].is_string(), cfg!(target_os = "linux"), "{events:?}");
    assert_eq!(events[0]["systemStart"], events[1]["systemStart"]);
}

#[test]
fn another_logs_entries_leave_a_logs_repeats_counted() {
    let root = Scratch::new();
    let (quiet, busy) = (root.join("quiet"), root.join("busy"));
    let repeat = || with_log(&quiet, || log(Severity::Error, padded("an error that repeats".into())));
    repeat();
    with_log(&busy, || (0..=COUNTED).for_each(|n| log(Severity::Error, padded(format!("busy {n}")))));
    repeat();
    assert_eq!(entries(&quiet, Severity::Error).len(), 1);
}

#[test]
fn a_log_counts_only_so_many_entries_and_writes_the_repeats_of_the_oldest() {
    let root = Scratch::new();
    let dir = root.join("log");
    with_log(&dir, || {
        (0..3).for_each(|_| log(Severity::Error, padded("the oldest".into())));
        (0..COUNTED).for_each(|n| log(Severity::Error, padded(format!("later {n}"))));
    });
    assert_eq!(lock(&SEEN).iter().filter(|h| h.dir == dir).count(), 64);
    let oldest: Vec<Option<Value>> = entries(&dir, Severity::Error)
        .iter()
        .filter(|e| e["message"].as_str().unwrap().starts_with("the oldest"))
        .map(|e| e.get("count").cloned())
        .collect();
    assert_eq!(oldest, [None, Some(json!(2))]);
}
