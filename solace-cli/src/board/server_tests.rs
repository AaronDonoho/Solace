use super::*;

#[test]
fn percent_encode_keeps_unreserved_and_escapes_the_rest() {
    assert_eq!(percent_encode("a b/é~-_.9"), "a%20b%2F%C3%A9~-_.9");
    assert_eq!(percent_encode(""), "");
}

/// A role model request stays at the root when the root is itself a project:
/// the project has no such route, so routing it there would refuse both a
/// save and a read.
#[test]
fn role_models_stay_at_the_root_when_the_root_is_a_project() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = Board::new(p.root.clone(), 0);
    assert!(!board.explicit(), "the root is one project");
    assert_eq!(board.route("/role-models").unwrap(), None);
    let config = p.root.join("config.toml");
    crate::board::setup::with_config(&config, || {
        let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
        let saved = board.projects_api("POST", "/role-models", &json!({"role": "worker", "default": "cc"})).unwrap();
        let worker = saved.as_array().unwrap().iter().find(|role| role["role"] == "worker").unwrap();
        assert_eq!(worker["default"].as_str(), Some("cc"));
        assert_eq!(board.projects_api("GET", "/role-models", &json!({})).unwrap(), saved);
    });
}

/// A stream that fails on the server ends the response, so the browser sees
/// the stream close and reconnects instead of waiting forever.
#[test]
fn a_failing_stream_ends_the_connection() {
    use std::io::{Read, Write};
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    std::fs::write(p.root.join("solace.toml"), "invalid = [").unwrap();
    let board = std::sync::Arc::new(Board::new(scope::top(&p.root), 0));
    let reader = Events::new(board, None, Some("{\"tasks\":0}"));
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let worker = std::thread::spawn(move || {
        let request = server.recv().unwrap();
        respond_events(request, reader);
    });
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    socket.write_all(b"GET /events HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut response = Vec::new();
    let mut buf = [0; 1024];
    loop {
        let n = socket.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        response.extend_from_slice(&buf[..n]);
        if response.ends_with(b"0\r\n\r\n") {
            break;
        }
    }
    worker.join().unwrap();
    let text = String::from_utf8_lossy(&response);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(response.ends_with(b"0\r\n\r\n"), "{text}");
}

/// The stream's headers arrive at once, not only with its first event: a
/// client waits for them before it starts reading the stream.
#[test]
fn a_stream_sends_its_headers_before_the_first_event() {
    use std::io::{Read, Write};
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = std::sync::Arc::new(Board::new(scope::top(&p.root), 0));
    let reader = Events::new(board, Some(p.root.clone()), Some("{\"tasks\":0}"));
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        let request = server.recv().unwrap();
        respond_events(request, reader);
    });
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
    socket.write_all(b"GET /events HTTP/1.1\r\nHost: localhost\r\nLast-Event-ID: 0\r\n\r\n").unwrap();
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 200"), "{head:?}");
}

/// A panic in the stream reaches the browser as the end of the response, so
/// it reconnects instead of waiting on a connection that stays open.
#[test]
fn a_panicking_stream_ends_the_connection() {
    use std::io::{Read, Write};
    struct Boom;
    impl Read for Boom {
        fn read(&mut self, _out: &mut [u8]) -> std::io::Result<usize> {
            panic!("stream panic");
        }
    }
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let worker = std::thread::spawn(move || {
        let request = server.recv().unwrap();
        respond_events(request, Boom);
    });
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    socket.write_all(b"GET /events HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut response = Vec::new();
    let mut buf = [0; 1024];
    loop {
        let n = socket.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        response.extend_from_slice(&buf[..n]);
        if response.ends_with(b"0\r\n\r\n") {
            break;
        }
    }
    worker.join().unwrap();
    assert!(response.ends_with(b"0\r\n\r\n"), "{}", String::from_utf8_lossy(&response));
}

/// A reconnect's position comes from the header or, when a page opens a new
/// stream, from the query; the header wins if both name one.
#[test]
fn a_reconnect_position_comes_from_the_header_or_the_query() {
    assert_eq!(events_position("/events?last=%7B%22tasks%22%3A0%7D", None).as_deref(), Some("{\"tasks\":0}"));
    assert_eq!(events_position("/events", Some("7")).as_deref(), Some("7"));
    assert_eq!(events_position("/events?last=1", Some("2")).as_deref(), Some("2"));
    assert_eq!(events_position("/events", None), None);
}

/// A browser reconnects about every 3 seconds while the server keeps failing:
/// the same reason must not print a line on every attempt.
#[test]
fn a_repeating_stream_error_is_logged_once() {
    let now = std::time::Instant::now();
    let quiet = std::time::Duration::from_secs(60);
    let mut last = Vec::new();
    assert!(note_event_error(&mut last, "invalid solace.toml", now, quiet));
    assert!(!note_event_error(&mut last, "invalid solace.toml", now + std::time::Duration::from_secs(3), quiet));
    assert!(!note_event_error(&mut last, "invalid solace.toml", now + std::time::Duration::from_secs(30), quiet));
    let changed = now + std::time::Duration::from_secs(31);
    assert!(note_event_error(&mut last, "another reason", changed, quiet));
    assert!(!note_event_error(&mut last, "another reason", changed + std::time::Duration::from_secs(59), quiet));
    assert!(note_event_error(&mut last, "another reason", changed + quiet, quiet));
}

/// Two streams failing for different reasons take turns: neither is news again
/// until its own quiet period has passed.
#[test]
fn alternating_stream_errors_each_print_once() {
    let now = std::time::Instant::now();
    let quiet = std::time::Duration::from_secs(60);
    let mut last = Vec::new();
    assert!(note_event_error(&mut last, "database", now, quiet));
    assert!(note_event_error(&mut last, "config", now + std::time::Duration::from_secs(3), quiet));
    assert!(!note_event_error(&mut last, "database", now + std::time::Duration::from_secs(6), quiet));
    assert!(!note_event_error(&mut last, "config", now + std::time::Duration::from_secs(9), quiet));
    assert!(note_event_error(&mut last, "database", now + quiet, quiet));
    assert!(note_event_error(&mut last, "config", now + quiet + std::time::Duration::from_secs(3), quiet));
}

/// A stream that keeps failing with a new reason must not grow the remembered
/// reasons without end.
#[test]
fn many_stream_error_reasons_stay_bounded() {
    let now = std::time::Instant::now();
    let quiet = std::time::Duration::from_secs(60);
    let mut last = Vec::new();
    for i in 0..100 {
        assert!(note_event_error(&mut last, &format!("reason {i}"), now + std::time::Duration::from_secs(i), quiet,));
    }
    assert!(last.len() <= 8, "{last:?}");
}

/// An unreadable settings file leaves the snapshot without a role model
/// event, so open pickers keep their defaults instead of being cleared.
#[test]
fn a_bad_role_model_config_leaves_open_pickers_alone() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let config = p.root.join("config.toml");
    std::fs::write(&config, "invalid = [").unwrap();
    crate::board::setup::with_config(&config, || {
        let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
        let events = Events::new(board, None, Some("{\"tasks\":0}"));
        let state = events.strategy_state();
        assert!(!state.contains("roleModels"), "{state}");
    });
}

/// A readable settings file puts the role models in the snapshot, so open
/// pickers receive the saved defaults.
#[test]
fn a_readable_role_model_config_sends_the_snapshot_role_models() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let config = p.root.join("config.toml");
    std::fs::write(&config, "[role_models.strategist]\ndefault = \"m1\"\n").unwrap();
    crate::board::setup::with_config(&config, || {
        let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
        let events = Events::new(board, None, Some("{\"tasks\":0}"));
        let state = events.strategy_state();
        let role_models = state
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str::<serde_json::Value>(data).unwrap())
            .find_map(|event| event.get("roleModels").cloned())
            .unwrap_or_else(|| panic!("no roleModels event in {state}"));
        let strategist = role_models.as_array().unwrap().iter().find(|role| role["role"] == "strategist").unwrap();
        assert_eq!(strategist["default"].as_str(), Some("m1"), "{state}");
    });
}

#[test]
fn about_stays_at_the_root_when_the_root_is_a_project() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = Board::new(p.root.clone(), 0);
    assert!(!board.explicit(), "the root is one project");
    assert_eq!(board.route("/about").unwrap(), None);
    let board = std::sync::Arc::new(board);
    assert_eq!(board.projects_api("GET", "/about", &json!({})).unwrap(), json!({"version": env!("CARGO_PKG_VERSION")}));
}

fn design_value(id: &str, title: &str, tab: &str) -> Value {
    json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": id,
        "title": title,
        "tab": tab,
        "elements": [{
            "id": "screen",
            "type": "screen",
            "properties": {"width": "fill", "height": "fill"}
        }]
    })
}

#[test]
fn designs_at_a_project_root_list_and_read() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = Board::new(p.root.clone(), 0);
    assert!(!board.explicit(), "the root is one project");
    assert_eq!(board.route("/designs").unwrap(), None);
    assert_eq!(board.route("/designs/0123456789abcdef").unwrap(), None);
    let board = std::sync::Arc::new(board);
    assert_eq!(board.projects_api("GET", "/designs", &json!({})).unwrap(), json!({"designs": [], "invalid": []}));
    let dir = p.root.join("designs");
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    std::fs::write(dir.join("notes.txt"), "not a design").unwrap();
    let home = design_value("aaaaaaaaaaaaaaaa", "Home", "architecture");
    let settings = design_value("bbbbbbbbbbbbbbbb", "Settings", "ui");
    std::fs::write(dir.join("aaaaaaaaaaaaaaaa.json"), home.to_string()).unwrap();
    std::fs::write(dir.join("bbbbbbbbbbbbbbbb.json"), settings.to_string()).unwrap();
    std::fs::write(dir.join("cccccccccccccccc.json"), "{").unwrap();
    let mismatch = design_value("dddddddddddddddd", "Mismatch", "ui");
    std::fs::write(dir.join("eeeeeeeeeeeeeeee.json"), mismatch.to_string()).unwrap();

    let listed = board.projects_api("GET", "/designs", &json!({})).unwrap();
    assert_eq!(
        listed["designs"],
        json!([
            {"id": "aaaaaaaaaaaaaaaa", "title": "Home", "tab": "architecture", "version": 0},
            {"id": "bbbbbbbbbbbbbbbb", "title": "Settings", "tab": "ui", "version": 0}
        ])
    );
    assert_eq!(listed["invalid"].as_array().unwrap().len(), 2, "{listed}");
    assert_eq!(listed["invalid"][0]["file"], "cccccccccccccccc.json");
    assert!(listed["invalid"][0]["reason"].as_str().unwrap().starts_with("E7033"), "{listed}");
    assert_eq!(listed["invalid"][1]["file"], "eeeeeeeeeeeeeeee.json");
    assert!(listed["invalid"][1]["reason"].as_str().unwrap().contains("does not match"), "{listed}");

    assert_eq!(board.projects_api("GET", "/designs/bbbbbbbbbbbbbbbb", &json!({})).unwrap(), settings);
    let bad = board.projects_api("GET", "/designs/cccccccccccccccc", &json!({})).unwrap_err();
    assert!(bad.0.starts_with("E7033"), "{}", bad.0);
    let missing = board.projects_api("GET", "/designs/ffffffffffffffff", &json!({})).unwrap_err();
    assert!(missing.0.starts_with("E7023"), "{}", missing.0);
    let traversal = board.projects_api("GET", "/designs/..%2F..%2Fsecret", &json!({})).unwrap_err();
    assert!(traversal.0.starts_with("E7023"), "{}", traversal.0);
}

#[test]
fn designs_list_when_the_root_is_not_a_project() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    assert!(board.explicit(), "the root is not one project");
    assert_eq!(board.route("/designs").unwrap(), None);
    assert_eq!(board.route("/designs/0123456789abcdef").unwrap(), None);
    assert_eq!(board.projects_api("GET", "/designs", &json!({})).unwrap(), json!({"designs": [], "invalid": []}));
    let design = design_value("0123456789abcdef", "Home", "ui");
    std::fs::create_dir_all(root.join("designs")).unwrap();
    std::fs::write(root.join("designs/0123456789abcdef.json"), design.to_string()).unwrap();
    assert_eq!(
        board.projects_api("GET", "/designs", &json!({})).unwrap(),
        json!({"designs": [{"id": "0123456789abcdef", "title": "Home", "tab": "ui", "version": 0}], "invalid": []})
    );
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap(), design);
}

#[test]
fn a_missing_design_is_a_404() {
    use std::io::{Read, Write};
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let worker = std::thread::spawn(move || {
        let request = server.recv().unwrap();
        let url = request.url().to_string();
        let result = board.projects_api("GET", &url, &json!({}));
        respond_json(request, result);
    });
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
    socket.write_all(b"GET /designs/0123456789abcdef HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    worker.join().unwrap();
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 404"), "{head:?}");
}

#[test]
fn a_broken_design_is_a_409() {
    use std::io::{Read, Write};
    let root = crate::testing::Scratch::new();
    std::fs::create_dir_all(root.join("designs")).unwrap();
    std::fs::write(root.join("designs/0123456789abcdef.json"), "{").unwrap();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let worker = std::thread::spawn(move || {
        let request = server.recv().unwrap();
        let url = request.url().to_string();
        let result = board.projects_api("GET", &url, &json!({}));
        respond_json(request, result);
    });
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
    socket.write_all(b"GET /designs/0123456789abcdef HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    worker.join().unwrap();
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 409"), "{head:?}");
}

#[test]
fn design_versions_list_read_and_restore() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let first = design_value("0123456789abcdef", "First", "architecture");
    let second = design_value("0123456789abcdef", "Second", "architecture");
    let third = design_value("0123456789abcdef", "Third", "architecture");
    for design in [&first, &second, &third] {
        crate::design::save(&root, design, crate::design::Source::Human).unwrap();
    }
    let listed = board.projects_api("GET", "/designs/0123456789abcdef/versions", &json!({})).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 3, "{listed}");
    assert_eq!(listed[0]["number"], json!(3));
    assert!(listed[0].get("design").is_none(), "{listed}");
    let one = board.projects_api("GET", "/designs/0123456789abcdef/versions/2", &json!({})).unwrap();
    assert_eq!(one["design"], second);
    let restored = board.projects_api("POST", "/designs/0123456789abcdef/restore", &json!({"version": 1})).unwrap();
    assert_eq!(restored.as_array().unwrap().len(), 4, "{restored}");
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap(), first);
    let unknown = board.projects_api("POST", "/designs/0123456789abcdef/restore", &json!({"version": 9})).unwrap_err();
    assert!(unknown.0.starts_with("E7023"), "{}", unknown.0);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap(), first);
    let bad = board.projects_api("GET", "/designs/0123456789abcdef/versions/two", &json!({})).unwrap_err();
    assert!(bad.0.starts_with("E7001"), "{}", bad.0);
    let missing = board.projects_api("POST", "/designs/0123456789abcdef/restore", &json!({})).unwrap_err();
    assert!(missing.0.starts_with("E7001"), "{}", missing.0);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef/versions/2", &json!({})).unwrap()["design"], second);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef/versions/3", &json!({})).unwrap()["design"], third);
}

#[test]
fn design_version_routes_refuse_an_address_without_an_id() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let listed = board.projects_api("GET", "/designs/versions", &json!({})).unwrap_err();
    assert!(listed.0.starts_with("E7023"), "{}", listed.0);
    let restored = board.projects_api("POST", "/designs/restore", &json!({"version": 1})).unwrap_err();
    assert!(restored.0.starts_with("E7001"), "{}", restored.0);
    let plus = board.projects_api("GET", "/designs/0123456789abcdef/versions/+3", &json!({})).unwrap_err();
    assert!(plus.0.starts_with("E7001"), "{}", plus.0);
}

/// D-240: a new connection's replay carries design runs on their own, so the
/// Strategy page never sees them.
#[test]
fn design_runs_replay_apart_from_strategy_runs() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let top = crate::scope::top(&p.root);
    std::fs::create_dir_all(top.join(".solace/design/runs")).unwrap();
    std::fs::write(
        top.join(".solace/design/runs/d1.json"),
        json!({"id":"d1","kind":"design","state":"running","context":{"kind":"page"},"notes":[]}).to_string(),
    )
    .unwrap();
    let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
    let events = Events::new(board, None, Some("{\"tasks\":0}"));
    let state = events.strategy_state();
    let data: Vec<Value> = state.lines().filter_map(|line| line.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap()).collect();
    let runs = data.iter().find_map(|event| event.get("designRuns").cloned()).unwrap_or_else(|| panic!("no designRuns in {state}"));
    assert_eq!(runs[0]["id"], "d1", "{state}");
    let strategy = data.iter().find_map(|event| event.get("strategyRuns").cloned()).unwrap_or_else(|| panic!("no strategyRuns in {state}"));
    assert_eq!(strategy, json!([]), "{state}");
}

/// A new stream's task lists carry only the run fields a page reads, while
/// opening the task still returns them whole.
#[test]
fn a_snapshot_trims_task_runs_but_a_task_opens_whole() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let mut t = crate::board::task_model::new_task("Sized", "", &json!("backlog"), 1.);
    let id = t["id"].as_str().unwrap().to_string();
    t["runs"] = json!([{"id":"r1","kind":"work","state":"running","changes":["app.main"]}]);
    crate::tasks::put(&p.store, &t).unwrap();
    let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
    let mut events = Events::new(board, None, Some("{\"tasks\":0}"));
    let state = events.snapshot().unwrap();
    let tasks = state
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|data| serde_json::from_str::<Value>(data).unwrap())
        .find_map(|event| event.get("tasks").cloned())
        .unwrap_or_else(|| panic!("no tasks event in {state}"));
    let listed = tasks.as_array().unwrap().iter().find(|t| t["id"] == id.as_str()).unwrap();
    assert!(listed["runs"][0].get("changes").is_none(), "{listed}");
    let opened = crate::board::task_model::read_task_api(&p.root, &["tasks", id.as_str()]).unwrap();
    assert_eq!(opened["runs"][0]["changes"], json!(["app.main"]), "{opened}");
}

/// A task with no project still rides the root's stream, trimmed.
#[test]
fn homeless_tasks_on_the_root_stream_keep_only_listed_run_fields() {
    let root = crate::testing::Scratch::new().with(&[
        ("solace.toml", "projects = [\"sub\"]\n"),
        (
            ".solace/tasks/t1.json",
            concat!(
                r#"{"id":"t1","column":"backlog","home":"web","scope":["sub","web"],"#,
                r#""runs":[{"id":"r1","kind":"work","state":"running","changes":["app.main"]}],"notes":[]}"#,
            ),
        ),
        ("sub/.solace/keep", ""),
    ]);
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let events = Events::new(board, None, Some("{\"tasks\":0}"));
    let state = events.strategy_state();
    let homeless = state
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|data| serde_json::from_str::<Value>(data).unwrap())
        .find(|event| event["noProject"] == json!(true))
        .unwrap_or_else(|| panic!("no homeless task in {state}"));
    let t = homeless["tasks"].as_array().unwrap().iter().find(|t| t["id"] == "t1").unwrap();
    assert!(t["runs"][0].get("changes").is_none(), "{t}");
}

/// Answered questions leave a run list only once the run ended; an open run
/// keeps them, and design runs follow the same rule.
#[test]
fn run_lists_drop_questions_only_from_ended_runs() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let top = crate::scope::top(&p.root);
    let strategy = top.join(".solace/strategy/runs");
    std::fs::create_dir_all(&strategy).unwrap();
    std::fs::write(
        strategy.join("ended.json"),
        json!({"id":"ended","kind":"strategy","state":"ended","started":1,"questions":[{"id":"q1"}],"notes":[]}).to_string(),
    )
    .unwrap();
    std::fs::write(
        strategy.join("open.json"),
        json!({"id":"open","kind":"strategy","state":"running","started":2,"questions":[{"id":"q2"}],"notes":[]}).to_string(),
    )
    .unwrap();
    let design_dir = top.join(".solace/design/runs");
    std::fs::create_dir_all(&design_dir).unwrap();
    std::fs::write(
        design_dir.join("d1.json"),
        json!({"id":"d1","kind":"design","state":"ended","started":3,"questions":[{"id":"q3"}],"notes":[]}).to_string(),
    )
    .unwrap();
    let board = std::sync::Arc::new(Board::new(p.root.clone(), 0));
    let events = Events::new(board, None, Some("{\"tasks\":0}"));
    let state = events.strategy_state();
    let data: Vec<Value> =
        state.lines().filter_map(|line| line.strip_prefix("data: ")).map(|data| serde_json::from_str(data).unwrap()).collect();
    let runs = data.iter().find_map(|event| event.get("strategyRuns").cloned()).unwrap();
    let ended = runs.as_array().unwrap().iter().find(|run| run["id"] == "ended").unwrap();
    let open = runs.as_array().unwrap().iter().find(|run| run["id"] == "open").unwrap();
    assert!(ended.get("questions").is_none(), "{ended}");
    assert_eq!(open["questions"], json!([{"id":"q2"}]), "{open}");
    let design = data.iter().find_map(|event| event.get("designRuns").cloned()).unwrap();
    assert!(design[0].get("questions").is_none(), "{design}");
}

#[test]
fn design_rename_delete_and_undo_routes() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let first = design_value("0123456789abcdef", "First", "architecture");
    crate::design::save(&root, &first, crate::design::Source::Human).unwrap();
    let renamed = board.projects_api("POST", "/designs/0123456789abcdef/rename", &json!({"title": "Renamed"})).unwrap();
    assert_eq!(renamed["title"], json!("Renamed"));
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap()["title"], json!("Renamed"));
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef/versions", &json!({})).unwrap().as_array().unwrap().len(), 2);
    let listed = board.projects_api("DELETE", "/designs/0123456789abcdef", &json!({})).unwrap();
    assert!(listed["designs"].as_array().unwrap().is_empty(), "{listed}");
    assert!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap_err().0.starts_with("E7023"));
    assert!(board.projects_api("GET", "/designs/0123456789abcdef/versions", &json!({})).unwrap_err().0.starts_with("E7023"));
    let back = board.projects_api("POST", "/designs/0123456789abcdef/undo", &json!({})).unwrap();
    assert_eq!(back["designs"][0]["title"], json!("Renamed"));
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap()["title"], json!("Renamed"));
    let blank = board.projects_api("POST", "/designs/0123456789abcdef/rename", &json!({"title": " "})).unwrap_err();
    assert!(blank.0.starts_with("E7033"), "{}", blank.0);
}

#[test]
fn design_edit_route_saves_each_operation_as_a_human_version() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let original = json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": "0123456789abcdef",
        "title": "Home",
        "tab": "ui",
        "elements": [{
            "id": "screen",
            "type": "screen",
            "properties": {"width": "fill", "height": "fill"},
            "children": [
                {"id": "heading", "type": "text", "properties": {"width": "hug", "height": "hug", "text": "Home"}},
                {"id": "note", "type": "text", "properties": {"width": "hug", "height": "hug", "text": "Note"}}
            ]
        }]
    });
    crate::design::save(&root, &original, crate::design::Source::Human).unwrap();
    let edit =
        |operations: Value| board.projects_api("POST", "/designs/0123456789abcdef/edit", &json!({"operations": operations})).unwrap();
    let mut expected = original.clone();
    let add = json!([{
        "op": "add",
        "parent": "screen",
        "index": 0,
        "element": {"id": "body", "type": "text", "properties": {"width": "hug", "height": "hug", "text": "Body"}}
    }]);
    let added = edit(add.clone());
    crate::design::apply(&mut expected, add.as_array().unwrap()).unwrap();
    assert_eq!(added, expected);
    let set = json!([{"op": "set", "id": "heading", "field": "properties", "property": "text", "value": "Welcome"}]);
    let changed = edit(set.clone());
    crate::design::apply(&mut expected, set.as_array().unwrap()).unwrap();
    assert_eq!(changed, expected);
    let moved = json!([{"op": "move", "id": "note", "parent": "screen", "index": 0}]);
    let moved_design = edit(moved.clone());
    crate::design::apply(&mut expected, moved.as_array().unwrap()).unwrap();
    assert_eq!(moved_design, expected);
    let removed = json!([{"op": "remove", "id": "body"}]);
    let removed_design = edit(removed.clone());
    crate::design::apply(&mut expected, removed.as_array().unwrap()).unwrap();
    assert_eq!(removed_design, expected);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap(), expected);
    let versions = board.projects_api("GET", "/designs/0123456789abcdef/versions", &json!({})).unwrap();
    assert_eq!(versions.as_array().unwrap().len(), 5, "{versions}");
    for version in versions.as_array().unwrap() {
        assert_eq!(version["source"]["kind"], "human", "{version}");
    }
}

#[test]
fn a_refused_design_edit_saves_nothing() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let original = json!({
        "schemaVersion": crate::design::SCHEMA_VERSION,
        "id": "0123456789abcdef",
        "title": "Home",
        "tab": "ui",
        "elements": [{
            "id": "screen",
            "type": "screen",
            "properties": {"width": "fill", "height": "fill"},
            "children": [
                {"id": "heading", "type": "text", "properties": {"width": "hug", "height": "hug", "text": "Home"}}
            ]
        }]
    });
    crate::design::save(&root, &original, crate::design::Source::Human).unwrap();
    let invalid = board
        .projects_api(
            "POST",
            "/designs/0123456789abcdef/edit",
            &json!({"operations": [{"op": "set", "id": "heading", "field": "properties", "property": "width", "value": "sideways"}]}),
        )
        .unwrap_err();
    assert!(invalid.0.starts_with("E7033") && invalid.0.contains("\"heading\""), "{}", invalid.0);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap(), original);
    let missing = board
        .projects_api("POST", "/designs/0123456789abcdef/edit", &json!({"operations": [{"op": "remove", "id": "ghost"}]}))
        .unwrap_err();
    assert!(missing.0.starts_with("E7033") && missing.0.contains("\"ghost\""), "{}", missing.0);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef", &json!({})).unwrap(), original);
    let unknown = board.projects_api("POST", "/designs/fedcba9876543210/edit", &json!({"operations": []})).unwrap_err();
    assert!(unknown.0.starts_with("E7023"), "{}", unknown.0);
    let malformed = board.projects_api("POST", "/designs/0123456789abcdef/edit", &json!({})).unwrap_err();
    assert!(malformed.0.starts_with("E7001"), "{}", malformed.0);
    let unchanged = board.projects_api("POST", "/designs/0123456789abcdef/edit", &json!({"operations": []})).unwrap();
    assert_eq!(unchanged, original);
    assert_eq!(board.projects_api("GET", "/designs/0123456789abcdef/versions", &json!({})).unwrap().as_array().unwrap().len(), 1);
}

fn release_draft(root: &std::path::Path, version: &str, text: &str) -> std::path::PathBuf {
    let dir = root.join(crate::releases::folder(root)).join(version);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("release.json"), json!({"version": version, "time": 1, "artifacts": []}).to_string()).unwrap();
    std::fs::write(dir.join("notes.json"), json!({"version": version, "state": "draft", "text": text}).to_string()).unwrap();
    dir
}

#[test]
fn approving_edited_release_notes_keeps_them_with_the_release() {
    let root = crate::testing::Scratch::new();
    release_draft(&root, "1.0.0", "old draft");
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let saved = board.projects_api("POST", "/releases/1.0.0/notes/approve", &json!({"text": "# Notes\nEdited by hand"})).unwrap();
    assert_eq!(saved["notes"]["state"], json!("approved"));
    assert_eq!(saved["notes"]["text"], json!("# Notes\nEdited by hand"));
    let restarted = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let read = restarted.projects_api("GET", "/releases/1.0.0", &json!({})).unwrap();
    assert_eq!(read["notes"]["state"], json!("approved"));
    assert_eq!(read["notes"]["text"], json!("# Notes\nEdited by hand"));
    assert!(crate::releases::save_draft(&root, "1.0.0", "late draft").is_err());
    let read = restarted.projects_api("GET", "/releases/1.0.0", &json!({})).unwrap();
    assert_eq!(read["notes"]["text"], json!("# Notes\nEdited by hand"));
}

#[test]
fn rejecting_release_notes_stores_none_and_ends_the_open_draft_run() {
    let root = crate::testing::Scratch::new();
    let dir = release_draft(&root, "1.0.0", "old draft");
    let runs = root.join(".solace/release-notes");
    std::fs::create_dir_all(&runs).unwrap();
    std::fs::write(
        runs.join("open.json"),
        json!({
            "id": "open",
            "kind": crate::board::roles::NOTES_RUN,
            "state": "running",
            "context": {"kind": "release", "id": "1.0.0"},
            "notes": [],
            "questions": []
        })
        .to_string(),
    )
    .unwrap();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    let rejected = board.projects_api("POST", "/releases/1.0.0/notes/reject", &json!({})).unwrap();
    assert_eq!(rejected["notes"], Value::Null);
    assert!(!dir.join("notes.json").exists());
    let read = board.projects_api("GET", "/releases/1.0.0", &json!({})).unwrap();
    assert_eq!(read["notes"], Value::Null);
    assert!(crate::tasks::strategy::notes_runs(&root).into_iter().all(|run| run["state"] == "ended"));
}

#[test]
fn rejecting_approved_notes_keeps_them_with_the_release() {
    let root = crate::testing::Scratch::new();
    release_draft(&root, "1.0.0", "old draft");
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    board.projects_api("POST", "/releases/1.0.0/notes/approve", &json!({"text": "# Approved"})).unwrap();
    let refused = board.projects_api("POST", "/releases/1.0.0/notes/reject", &json!({}));
    let e = refused.unwrap_err();
    assert!(e.0.contains("E7023"), "{}", e.0);
    let read = board.projects_api("GET", "/releases/1.0.0", &json!({})).unwrap();
    assert_eq!(read["notes"]["state"], json!("approved"));
    assert_eq!(read["notes"]["text"], json!("# Approved"));
}

/// A workflow row the workflow stream has not sent keeps tasks from
/// moving past it, so a later poll can send it first (D-78).
#[test]
fn a_workflow_row_waits_for_the_workflow_stream_before_tasks_advance() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let top = crate::scope::top(&p.root);
    let board = std::sync::Arc::new(Board::new(top, 0));
    let last = json!({"tasks": 0, ".": 0}).to_string();
    let mut events = Events::new(board, Some(p.root.clone()), Some(&last));
    let store = crate::board::task_model::open(&p.root).unwrap();
    let workflow = crate::board::task_model::flow(&p.root).unwrap();
    crate::board::task_model::event(&store, json!({"workflow": workflow.clone()})).unwrap();
    assert_eq!(events.next_task().unwrap(), None);
    assert_eq!(events.tasks, 0);
    let text = events.next_workflow().unwrap().expect("no workflow event");
    let data = text.lines().find_map(|line| line.strip_prefix("data: ")).expect("no data line");
    let event: Value = serde_json::from_str(data).unwrap();
    assert_eq!(event["workflow"], workflow);
}

#[test]
fn the_checklist_installs_only_gleam_and_erlang() {
    let top = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(top.to_path_buf(), 0));
    let e = board.projects_api("POST", "/setup/install", &json!({"tool": "node"})).unwrap_err();
    assert!(e.0.starts_with("E7001"), "{}", e.0);
    assert!(board.projects_api("POST", "/setup/install", &json!({})).is_err());
}

/// The checklist asks Solace's own copy (D-264): an installed Gleam passes,
/// and an Erlang it hasn't installed yet offers Install.
#[test]
fn a_tool_solace_installed_passes_the_checklist() {
    let top = crate::testing::Scratch::new();
    let tools = top.join("tools");
    let board = std::sync::Arc::new(Board::new(top.to_path_buf(), 0));
    let setup = crate::tools::with_folder(&tools, || {
        let gleam = crate::tools::program_folder("gleam").unwrap().join("gleam");
        crate::testing::write_program(&gleam, "#!/bin/sh\necho gleam 1.19.2\n");
        board.projects_api("GET", "/setup", &json!({})).unwrap()
    });
    let item = |id: &str| setup["items"].as_array().unwrap().iter().find(|item| item["id"] == id).cloned().unwrap();
    assert_eq!(item("gleam")["ok"], true, "{setup}");
    assert_eq!(item("erlang")["ok"], false, "{setup}");
    assert_eq!(item("erlang")["install"], cfg!(any(target_os = "linux", target_os = "macos")), "{setup}");
}

/// The watcher lists projects before its pass: one deleted since keeps no folder.
#[test]
fn a_deleted_project_is_not_recreated_by_a_watcher_pass() {
    let top = crate::testing::Scratch::new();
    let root = top.join("gone");
    let board = Board::new(top.to_path_buf(), 0);
    let mut previous = HashMap::from([(root.clone(), Some(b"[board]".to_vec()))]);
    let mut flows = HashMap::from([(root.clone(), Some(json!({"columns": []})))]);
    board.watch_project(&root, true, &mut previous, &mut flows);
    assert!(!root.exists(), "a watcher pass recreated a deleted project's folder");
}

/// `GET /tasks/{id}/dependents` answers with the tasks that depend on it.
#[test]
fn a_tasks_dependents_are_found_by_its_address() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let needed = crate::board::server::api(&p.root, "POST", "/tasks", json!({"title": "Sessions"})).unwrap();
    let mut login = crate::board::server::api(&p.root, "POST", "/tasks", json!({"title": "Login"})).unwrap();
    login["dependsOn"] = json!([needed["id"]]);
    crate::tasks::store::put(&p, &login).unwrap();
    let top = crate::scope::top(&p.root);
    let address = format!("/tasks/{}/dependents", needed["id"].as_str().unwrap());
    let found = lookup_route(&top, "GET", &address).unwrap().unwrap();
    let column = crate::board::task_model::task(&p.root, login["id"].as_str().unwrap()).unwrap()["column"].clone();
    assert_eq!(found, json!({"tasks": [{"id": login["id"], "title": "Login", "column": column}]}));
    assert!(lookup_route(&top, "POST", &address).is_none());
}

#[test]
fn a_system_review_needs_known_kinds() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    for body in [json!({}), json!({"kinds": []}), json!({"kinds": ["speed"]}), json!({"kinds": ["security", 3]})] {
        let e = board.projects_api("POST", "/system-reviews", &body).unwrap_err();
        assert!(e.0.starts_with("E7001"), "{body}: {}", e.0);
    }
    assert!(!root.join(".solace/system-reviews").exists(), "a refused review starts no run");
}

#[test]
fn system_reviews_stay_at_the_root_when_the_root_is_a_project() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = Board::new(p.root.clone(), 0);
    assert!(!board.explicit(), "the root is one project");
    for url in [
        "/system-reviews",
        "/system-reviews/read",
        "/system-reviews/log",
        "/system-reviews/schedules",
        "/system-reviews/schedules/a",
        "/system-reviews/missed",
        "/system-reviews/missed/read",
        "/system-reviews/missed/a/run",
        "/system-reviews/missed/a/skip",
        "/system-reviews/log?x=1",
        "/setup",
        "/setup/install",
    ] {
        assert_eq!(board.route(url).unwrap(), None, "{url} reaches the root");
    }
    assert_eq!(board.route("/system-review").unwrap(), Some((p.root.clone(), "/system-review".to_string())));
}

/// `GET /tasks/{id}/dependents` answers 400 for an id that can't name a task,
/// 404 for no such task, and an empty list for a task nothing depends on.
#[test]
fn a_tasks_dependents_need_a_known_task() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let alone = crate::board::server::api(&p.root, "POST", "/tasks", json!({"title": "Sessions"})).unwrap();
    let top = crate::scope::top(&p.root);
    let status = |id: &str| lookup_route(&top, "GET", &format!("/tasks/{id}/dependents")).unwrap().unwrap_err().0;
    assert_eq!(status("bad.id"), 400);
    assert_eq!(status("0123456789abcdef"), 404);
    let address = format!("/tasks/{}/dependents", alone["id"].as_str().unwrap());
    assert_eq!(lookup_route(&top, "GET", &address).unwrap().unwrap(), json!({"tasks": []}));
}

/// Solace's own Gleam that is there but doesn't start isn't shown as
/// working, and the checklist gives the reason it said.
#[test]
fn a_tool_solace_cannot_start_fails_the_checklist() {
    let top = crate::testing::Scratch::new();
    let tools = top.join("tools");
    let board = std::sync::Arc::new(Board::new(top.to_path_buf(), 0));
    let setup = crate::tools::with_folder(&tools, || {
        let gleam = crate::tools::program_folder("gleam").unwrap().join("gleam");
        crate::testing::write_program(&gleam, "#!/bin/sh\necho 'version GLIBC_2.36 not found' >&2\nexit 1\n");
        board.projects_api("GET", "/setup", &json!({})).unwrap()
    });
    let gleam = setup["items"].as_array().unwrap().iter().find(|item| item["id"] == "gleam").cloned().unwrap();
    assert_eq!(gleam["ok"], false, "{setup}");
    assert_eq!(gleam["why"], "Gleam didn't start: version GLIBC_2.36 not found", "{setup}");
}

#[test]
fn a_refused_second_start_is_not_taken_for_the_previous_server() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = Board::new(p.root.clone(), 0);
    let reason = "the app replaced it after it exited (signal: 9)";
    let handoff = json!({"server": "a", "reason": reason});
    let (refused, why, events) = crate::error_log::with_log(&p.root.join("log"), || {
        crate::cli::with_root(&p.root, || {
            crate::error_log::log_start("a");
            let held = board.lock_project(".", &p.root).unwrap();
            let refused = record_start(&board, Some("x".into()), &Value::Null).is_err();
            drop(held);
            crate::error_log::log_start("b");
            let why = crate::board::stops::previous_end(&p.root, "b", &handoff);
            (refused, why, crate::error_log::logged(crate::error_log::Severity::Event))
        })
    });
    assert!(refused, "a second server is refused");
    assert_eq!(why.as_deref(), Some(reason));
    let stops: Vec<&Value> = events.iter().filter(|e| e["message"] == "server stopped").collect();
    assert_eq!(stops.len(), 1, "{events:?}");
    assert_eq!(stops[0]["server"], "a");
    assert!(!events.iter().any(|e| e["server"] == "x"), "{events:?}");
}

/// Sends one request to a board of `root` through its routes, from its own
/// address or another site's, and gives back the reply's head.
fn ask(root: &std::path::Path, method: &str, path: &str, body: &str, own: bool) -> String {
    use std::io::{Read, Write};
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), port));
    let host = if own { format!("127.0.0.1:{port}") } else { "elsewhere.example".to_string() };
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    write!(socket, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    answer(server.recv().unwrap(), &board);
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// D-58: Assign refused while an Unexpected Changes task is open (E7012) is a
/// refusal that works as intended: logged as refused, with its task, never as an error.
#[test]
fn an_assign_refused_for_unexpected_changes_is_logged_as_refused() {
    let root = crate::testing::Scratch::new()
        .with(&[("gleam.toml", "name = \"app\"\nversion = \"1.0.0\"\n"), ("src/app.gleam", "pub fn f() -> Int {\n  1\n}\n")]);
    crate::import(&root).unwrap();
    let s = crate::board::open(&root).unwrap();
    let mut odd = api(&s.root, "POST", "/tasks", json!({"title": "Odd"})).unwrap();
    odd["unexpected"] = json!(true);
    odd["column"] = json!("needs_review");
    crate::tasks::put(&s, &odd).unwrap();
    let other = api(&s.root, "POST", "/tasks", json!({"title": "Other"})).unwrap();
    let oid = other["id"].as_str().unwrap().to_string();
    api(&s.root, "POST", &format!("/tasks/{oid}/actions"), json!({"action": "plan"})).unwrap();
    let (refused, errors) = crate::error_log::with_log(&root.join("error-log"), || {
        let head = ask(&root, "POST", &format!("/tasks/{oid}/actions"), r#"{"action":"assign","model":"x"}"#, true);
        assert!(head.starts_with("HTTP/1.1 409"), "{head}");
        (crate::error_log::logged(crate::error_log::Severity::Refused), crate::error_log::logged(crate::error_log::Severity::Error))
    });
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(refused.len(), 1, "{refused:?}");
    let e = &refused[0];
    assert_eq!((&e["code"], &e["task"]), (&json!("E7012"), &json!(oid)));
    assert_eq!(e["action"], json!(format!("POST /tasks/{oid}/actions")));
}

/// An error reply is logged once while it repeats, and a reply that succeeds isn't logged.
#[test]
fn a_failed_request_is_logged_once_however_often_it_repeats() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let errors = crate::error_log::with_log(&p.root.join("error-log"), || {
        for _ in 0..3 {
            assert!(ask(&p.root, "GET", "/strategy/runs/0123456789abcdef", "", true).starts_with("HTTP/1.1 404"));
        }
        assert!(ask(&p.root, "GET", "/vision", "", true).starts_with("HTTP/1.1 200"));
        (crate::error_log::logged(crate::error_log::Severity::Refused), crate::error_log::logged(crate::error_log::Severity::Error))
    });
    assert_eq!(errors.1, Vec::<Value>::new());
    assert_eq!(errors.0.len(), 1, "{:?}", errors.0);
    assert_eq!((&errors.0[0]["code"], &errors.0[0]["run"]), (&json!("E7023"), &json!("0123456789abcdef")));
}

/// A page's script error is logged, cut short; one sent from another site is refused.
#[test]
fn a_pages_error_is_logged_cut_short_and_only_from_this_server() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let report = json!({"kind": "script", "message": "x".repeat(5000), "where": "/app.js:1:2"}).to_string();
    let errors = crate::error_log::with_log(&p.root.join("error-log"), || {
        assert!(ask(&p.root, "POST", "/page-errors", &report, false).starts_with("HTTP/1.1 403"));
        assert!(ask(&p.root, "POST", "/page-errors", &report, true).starts_with("HTTP/1.1 200"));
        crate::error_log::logged(crate::error_log::Severity::Error)
    });
    assert_eq!(errors.len(), 1, "{errors:?}");
    let e = &errors[0];
    assert_eq!((&e["function"], &e["action"], &e["cause"]), (&json!("page"), &json!("script"), &json!("/app.js:1:2")));
    assert!(e["message"].as_str().unwrap().len() <= 500, "{e}");
}

/// A request to a run whose record can't be read is logged as an error with
/// the read failure; one to a run with no record is refused, saying that.
#[test]
fn a_request_to_an_unknown_run_is_logged_with_why() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let rid = "0123456789abcdef";
    let path = format!("/strategy/runs/{rid}/notes");
    let runs = p.root.join(".solace/strategy/runs");
    std::fs::create_dir_all(&runs).unwrap();
    let logged = |log: &str, status: &str| {
        crate::error_log::with_log(&p.root.join(log), || {
            let head = ask(&p.root, "POST", &path, r#"{"text":"a private note"}"#, true);
            assert!(head.starts_with(&format!("HTTP/1.1 {status}")), "{head}");
            (crate::error_log::logged(crate::error_log::Severity::Error), crate::error_log::logged(crate::error_log::Severity::Refused))
        })
    };
    let (errors, refused) = logged("missing-log", "404");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0]["cause"].as_str().unwrap().contains("it has no record"), "{refused:?}");
    crate::testing::cut_short(&runs.join(format!("{rid}.json")));
    let (errors, refused) = logged("damaged-log", "500");
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(errors.len(), 1, "{errors:?}");
    let e = &errors[0];
    assert_eq!((&e["code"], &e["run"]), (&json!("E7023"), &json!(rid)));
    assert!(e["cause"].as_str().unwrap().contains("can't be read: EOF"), "{e}");
    assert!(!e.to_string().contains("private"), "{e}");
}

#[test]
fn plan_usage_is_answered_at_the_root() {
    let project = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let workspace = crate::testing::Scratch::new();
    for (root, explicit) in [(project.root.clone(), false), (workspace.to_path_buf(), true)] {
        let board = std::sync::Arc::new(Board::new(root.clone(), 0));
        assert_eq!(board.explicit(), explicit);
        assert_eq!(board.route("/plan-usage").unwrap(), None);
        crate::board::setup::with_config(&workspace.join("config.toml"), || {
            assert!(board.projects_api("GET", "/plan-usage", &json!({})).unwrap().is_array());
        });
    }
}

/// A request for a run whose record is missing for a moment finds it; a request
/// for a malformed id is refused without a wait.
#[test]
fn a_run_missing_for_a_moment_is_found() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let rid = "0123456789abcdef";
    let runs = p.root.join(".solace/strategy/runs");
    std::fs::create_dir_all(&runs).unwrap();
    let record = runs.join(format!("{rid}.json"));
    let run = json!({"id": rid, "kind": "strategy", "state": "waiting", "started": 1, "notes": [], "questions": []});
    let path = format!("/strategy/runs/{rid}");
    for (method, path, body) in [("GET", path.clone(), ""), ("POST", format!("{path}/notes"), r#"{"text":"hello"}"#)] {
        let _ = std::fs::remove_file(&record);
        let (to, late) = (record.clone(), run.clone());
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            crate::jsonx::write(&to, &late).unwrap();
        });
        let head = ask(&p.root, method, &path, body, true);
        writer.join().unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{method}: {head}");
    }
    assert_eq!(crate::jsonx::read(&record).unwrap()["notes"][0]["text"], "hello");
    let start = std::time::Instant::now();
    let head = ask(&p.root, "GET", "/strategy/runs/no.such", "", true);
    assert!(head.starts_with("HTTP/1.1 404"), "{head}");
    assert!(start.elapsed() < std::time::Duration::from_millis(200));
}

#[test]
fn a_failed_system_review_is_listed_with_why() {
    let root = crate::testing::Scratch::new();
    let board = std::sync::Arc::new(Board::new(root.to_path_buf(), 0));
    crate::testing::open_review(&root, "r1");
    let running = board.projects_api("GET", "/system-reviews", &json!(null)).unwrap();
    assert_eq!((&running[0]["id"], &running[0]["state"], &running[0]["outcome"]), (&json!("r1"), &json!("running"), &json!(null)));
    crate::testing::fail_review(&root, "r1", "The agent is signed out.");
    let failed = board.projects_api("GET", "/system-reviews", &json!(null)).unwrap();
    assert_eq!(failed.as_array().unwrap().len(), 1);
    assert_eq!(
        (&failed[0]["state"], &failed[0]["outcome"], &failed[0]["reason"]),
        (&json!("ended"), &json!("failed"), &json!("The agent is signed out."))
    );
    assert!(failed[0]["ended"].is_u64(), "{failed}");
}

/// D-269: opening or changing a task whose local file is damaged is refused.
#[test]
fn a_damaged_task_is_refused_by_its_address() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let t = crate::board::server::api(&p.root, "POST", "/tasks", json!({"title": "Fix checkout"})).unwrap();
    let id = t["id"].as_str().unwrap();
    let local = crate::testing::damage_local_file(&p.root, id);
    for (method, body) in [("GET", ""), ("PATCH", r#"{"title":"Edited"}"#)] {
        let head = ask(&p.root, method, &format!("/tasks/{id}"), body, true);
        assert!(head.starts_with("HTTP/1.1 409"), "{method}: {head}");
    }
    assert!(ask(&p.root, "GET", "/tasks", "", true).starts_with("HTTP/1.1 200"));
    assert_eq!(std::fs::read_to_string(local).unwrap(), "{");
}

/// Each request the pages can make for the human leaves one entry of its own
/// name, done or refused; a read, and what a page sends by itself, leave none.
#[test]
fn every_action_is_recorded_once_through_its_route() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let id = "0123456789abcdef";
    let task = |rest: &str| format!("/tasks/{id}{rest}");
    let act = |name: &str| json!({"action": name}).to_string();
    let empty = || "{}".to_string();
    let requests: Vec<(&str, String, String, &str)> = vec![
        ("POST", "/tasks".into(), json!({"title": "One"}).to_string(), "create task"),
        ("PATCH", task(""), empty(), "edit task"),
        ("POST", task("/scope"), empty(), "change task projects"),
        ("POST", task("/archive"), empty(), "archive task"),
        ("POST", task("/actions"), act("assign"), "task: assign"),
        ("POST", task("/actions"), act("stop"), "task: stop"),
        ("POST", task("/actions"), act("pause"), "task: pause"),
        ("POST", task("/actions"), act("discuss"), "task: discuss"),
        ("POST", task("/actions"), act("my-own-step"), "task: other"),
        ("POST", "/builds".into(), json!({"version": 1}).to_string(), "start build"),
        ("POST", "/tests".into(), empty(), "run contract tests"),
        ("POST", "/builds/none/cancel".into(), empty(), "cancel build"),
        ("POST", "/builds/none/steps/1/task".into(), empty(), "file failed build step"),
        ("PUT", "/build/settings".into(), json!({"folder": 1}).to_string(), "change build settings"),
        ("POST", "/releases/1.0.0/notes".into(), empty(), "ask for release notes"),
        ("POST", "/releases/1.0.0/notes/approve".into(), empty(), "approve release notes"),
        ("POST", "/releases/1.0.0/notes/reject".into(), empty(), "reject release notes"),
        ("POST", format!("/designs/{id}/edit"), empty(), "save design"),
        ("POST", format!("/designs/{id}/restore"), empty(), "restore design"),
        ("POST", format!("/designs/{id}/rename"), empty(), "rename design"),
        ("POST", format!("/designs/{id}/undo"), empty(), "undo design deletion"),
        ("DELETE", format!("/designs/{id}"), empty(), "delete design"),
        ("POST", "/system-reviews".into(), empty(), "start system review"),
        ("POST", "/system-reviews/schedules".into(), empty(), "add review schedule"),
        ("PUT", "/system-reviews/schedules/none".into(), empty(), "change review schedule"),
        ("DELETE", "/system-reviews/schedules/none".into(), empty(), "remove review schedule"),
        ("POST", "/system-reviews/missed/none/run".into(), empty(), "answer missed review"),
        ("POST", "/system-reviews/missed/none/skip".into(), empty(), "answer missed review"),
        ("POST", "/strategy/runs".into(), empty(), "start strategy conversation"),
        ("POST", "/strategy/runs/none/end".into(), empty(), "end strategy conversation"),
        ("POST", "/design/runs".into(), empty(), "start design conversation"),
        ("POST", "/design/runs/none/end".into(), empty(), "end design conversation"),
        ("PUT", "/vision".into(), empty(), "change vision"),
        ("POST", "/features".into(), json!({"title": "One"}).to_string(), "add feature"),
        ("PATCH", "/features/none".into(), empty(), "change feature"),
        ("POST", "/milestones".into(), json!({"title": "One"}).to_string(), "add milestone"),
        ("PATCH", "/milestones/none".into(), empty(), "change milestone"),
        ("POST", "/personas".into(), empty(), "change personas"),
        ("POST", "/agent-settings".into(), empty(), "change agent settings"),
        ("POST", "/role-models".into(), empty(), "change role models"),
        ("POST", "/models/try-again".into(), empty(), "try model again"),
        ("POST", "/models".into(), empty(), "change models"),
        ("POST", "/languages".into(), empty(), "change languages"),
        ("POST", "/skills".into(), empty(), "change skills"),
        ("DELETE", "/skills/none".into(), empty(), "change skills"),
        ("POST", "/setup/install".into(), json!({"tool": "none"}).to_string(), "install tool"),
        ("POST", "/projects".into(), empty(), "add project"),
        ("POST", "/projects/new".into(), empty(), "create project"),
        ("DELETE", "/projects/none".into(), empty(), "remove project"),
        ("POST", "/migration/none".into(), empty(), "migrate"),
    ];
    crate::board::setup::with_config(&p.root.join("system.toml"), || {
        crate::error_log::with_log(&p.root.join("error-log"), || {
            for (method, path, body, name) in &requests {
                let before = usage::recorded().len();
                let head = ask(&p.root, method, path, body, true);
                let entries: Vec<Value> = usage::recorded().split_off(before).into_iter().filter(|e| e["event"] != "stuck").collect();
                let done = if head.starts_with("HTTP/1.1 200") { "action" } else { "refused" };
                assert_eq!(entries.len(), 1, "{method} {path}: {entries:?}");
                assert_eq!((&entries[0]["event"], &entries[0]["action"]), (&json!(done), &json!(name)), "{method} {path}");
            }
            let before = usage::recorded().len();
            for path in ["/tasks", "/projects", "/features", "/designs"] {
                ask(&p.root, "GET", path, "", true);
            }
            assert!(ask(&p.root, "POST", "/system-reviews/missed/read", "{}", true).starts_with("HTTP/1.1 200"));
            assert_eq!(usage::recorded().len(), before);
        })
    });
}

#[test]
fn a_page_counts_only_when_the_shell_says_it_was_shown() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let entries = crate::error_log::with_log(&p.root.join("error-log"), || {
        assert!(ask(&p.root, "GET", "/strategy", "", true).starts_with("HTTP/1.1 200"));
        assert!(ask(&p.root, "POST", "/pages/shown", r#"{"page":"solace-strategy"}"#, true).starts_with("HTTP/1.1 200"));
        assert!(ask(&p.root, "POST", "/pages/shown", r#"{"page":"my-secret"}"#, true).starts_with("HTTP/1.1 400"));
        assert!(ask(&p.root, "POST", "/pages/shown", r#"{"page":"solace-board"}"#, false).starts_with("HTTP/1.1 403"));
        usage::recorded()
    });
    assert_eq!(entries.iter().map(|e| &e["page"]).collect::<Vec<_>>(), [&json!("strategy")]);
}

#[test]
fn the_usage_summary_is_answered_at_the_root() {
    let project = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let workspace = crate::testing::Scratch::new();
    for root in [project.root.clone(), workspace.to_path_buf()] {
        let board = std::sync::Arc::new(Board::new(root.clone(), 0));
        assert_eq!(board.route("/usage-summary?period=all").unwrap(), None);
        let read = |url: &str| board.projects_api("GET", url, &json!({}));
        crate::error_log::with_log(&root.join("error-log"), || {
            let empty = read("/usage-summary").unwrap();
            assert_eq!(empty["notice"], "Nothing recorded yet. Use Solace for a while, then come back.");
            assert!(ask(&root, "POST", "/pages/shown", r#"{"page":"solace-strategy"}"#, true).starts_with("HTTP/1.1 200"));
            assert!(ask(&root, "GET", "/usage-summary?period=30", "", true).starts_with("HTTP/1.1 200"));
            let shown = read("/usage-summary?period=90").unwrap();
            assert!(shown["text"].as_str().unwrap().contains("\nUsed: Strategy 1\n"), "{shown}");
            assert!(read("/usage-summary?period=7").unwrap_err().0.starts_with("E7001"));
            assert!(read("/usage-summary?since=newest").unwrap_err().0.starts_with("E7001"));
        });
    }
}

#[test]
fn a_refused_second_start_leaves_the_alive_record() {
    let p = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
    let board = Board::new(p.root.clone(), 0);
    crate::error_log::with_log(&p.root.join("log"), || {
        crate::board::stops::record_alive(&p.root, "a");
        let recorded = crate::board::stops::last_alive(&p.root, "a");
        let _held = board.lock_project(".", &p.root).unwrap();
        assert!(record_start(&board, Some("x".into()), &Value::Null).is_err());
        assert!(recorded.is_some());
        assert_eq!(crate::board::stops::last_alive(&p.root, "a"), recorded);
    });
}

