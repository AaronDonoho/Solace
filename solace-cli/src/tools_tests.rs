use super::*;
use crate::testing::Scratch;

/// A Gleam archive holding a stand-in `gleam` that starts, and its checksum.
fn gleam_archive(dir: &Path) -> (Vec<u8>, String) {
    gleam_archive_running(dir, "#!/bin/sh\necho gleam 1.19.2\n")
}

fn pinned_gleam(sha256: &str) -> Release {
    Release {
        tool: "gleam",
        version: version("gleam"),
        systems: &[],
        url: "https://example.invalid/gleam.tar.gz",
        sha256: sha256.to_string().leak(),
        static_build: false,
    }
}

#[test]
fn a_download_that_misses_its_checksum_installs_nothing() {
    let dir = Scratch::new();
    let (bytes, _) = gleam_archive(&dir);
    let tools = dir.join("tools");
    let fetch = |_: &str, to: &Path| -> Result<(), Failure> { Ok(fs::write(to, &bytes)?) };
    let e = install_into(&[&pinned_gleam(&"0".repeat(64))], &tools, &fetch).unwrap_err();
    assert_eq!(e.0, "The Gleam download didn't match its checksum, so nothing was installed.");
    assert_eq!(fs::read_dir(&tools).unwrap().count(), 0, "neither the install nor its download is left");
    with_folder(&tools, || assert_eq!(crate::language::tool_path("gleam"), None));
}

#[test]
fn a_failed_download_names_the_tool_and_installs_nothing() {
    let dir = Scratch::new();
    let tools = dir.join("tools");
    let fetch = |_: &str, _: &Path| -> Result<(), Failure> { fail("curl: (6) Could not resolve host: github.com") };
    let e = install_into(&[&pinned_gleam(&"0".repeat(64))], &tools, &fetch).unwrap_err();
    assert_eq!(e.0, "Couldn't download Gleam: curl: (6) Could not resolve host: github.com");
    assert_eq!(fs::read_dir(&tools).unwrap().count(), 0);
}

#[test]
fn an_installed_tool_is_found_before_one_on_path() {
    let dir = Scratch::new();
    let (bytes, sum) = gleam_archive(&dir);
    let tools = dir.join("tools");
    let fetch = |_: &str, to: &Path| -> Result<(), Failure> { Ok(fs::write(to, &bytes)?) };
    install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap();
    let other = dir.join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("gleam"), "").unwrap();
    let found = crate::language::with_tool_path(&[other], || with_folder(&tools, || crate::language::tool_path("gleam")));
    assert_eq!(found, Some(tools.join(format!("gleam-{}", version("gleam"))).join("gleam")));
    let names: Vec<String> = fs::read_dir(&tools).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec![format!("gleam-{}", version("gleam"))], "the download is not kept");
}

#[test]
fn erlang_programs_are_found_in_its_bin_folder_and_put_first_on_path() {
    let tools = Path::new("/home/x/.local/share/solace/tools");
    with_folder(tools, || {
        let erlang = tools.join(format!("erlang-{}", version("erlang"))).join("bin");
        for program in ["erl", "erlc", "escript"] {
            assert_eq!(program_folder(program), Some(erlang.clone()));
        }
        assert_eq!(program_folder("node"), None);
        let mut cmd = Command::new("true");
        put_on_path(&mut cmd);
        let path = cmd.get_envs().find(|(k, _)| *k == "PATH").and_then(|(_, v)| v).unwrap().to_owned();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(dirs[..2], [tools.join(format!("gleam-{}", version("gleam"))), erlang]);
    });
}

#[test]
fn every_tool_is_pinned_once_per_system() {
    for system in ["x86_64-linux-gnu", "x86_64-linux-musl", "aarch64-linux-gnu", "aarch64-linux-musl", "x86_64-macos", "aarch64-macos"] {
        for tool in TOOLS {
            let count = |static_build: bool| {
                RELEASES.iter().filter(|r| r.tool == tool && r.static_build == static_build && r.systems.contains(&system)).count()
            };
            assert_eq!(count(false), 1, "{tool} on {system}");
            let fallback = tool == "erlang" && system.contains("linux");
            assert_eq!(count(true), usize::from(fallback), "static {tool} on {system}");
        }
    }
    for r in &RELEASES {
        assert_eq!(r.version, version(r.tool), "one version per tool");
        assert!(r.url.starts_with("https://") && r.sha256.len() == 64, "{}", r.url);
    }
}

#[test]
fn only_gleam_and_erlang_are_installed() {
    let e = install("node").unwrap_err();
    assert!(e.0.starts_with("E7001"), "{}", e.0);
}

/// Installs this computer's pinned tools into the real tools folder, over
/// the network, and runs Erlang from there.
#[test]
#[ignore = "downloads the pinned tools"]
fn the_pinned_tools_install_on_this_computer() {
    for tool in TOOLS {
        install(tool).unwrap();
    }
    let gleam = crate::language::tool_path("gleam").expect("gleam is installed");
    assert!(Command::new(gleam).arg("--version").output().unwrap().status.success());
    let erl = crate::language::tool_path("erl").expect("erl is installed");
    let out =
        Command::new(erl).args(["-noshell", "-eval", "io:format(\"~s\", [erlang:system_info(otp_release)]), halt()."]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "29", "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_computer_with_no_download_finds_its_tools_on_path() {
    let dir = Scratch::new();
    let other = dir.join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("gleam"), "").unwrap();
    let tools = dir.join("tools");
    let found = crate::language::with_tool_path(&[other.clone()], || {
        with_folder(&tools, || with_system(Some("riscv64-linux-gnu"), || crate::language::tool_path("gleam")))
    });
    assert_eq!(found, Some(other.join("gleam")));
    with_folder(&tools, || with_system(None, || assert_eq!(program_folder("erl"), None)));
    with_folder(&tools, || with_system(Some("x86_64-linux-gnu"), || assert!(program_folder("erl").is_some())));
}

#[test]
fn a_tool_folder_without_its_program_is_installed_again() {
    let dir = Scratch::new();
    let (bytes, sum) = gleam_archive(&dir);
    let tools = dir.join("tools");
    let dest = install_folder(&tools, "gleam");
    fs::create_dir_all(&dest).unwrap();
    with_folder(&tools, || assert_eq!(crate::language::tool_path("gleam"), None));
    let fetch = |_: &str, to: &Path| -> Result<(), Failure> { Ok(fs::write(to, &bytes)?) };
    install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap();
    assert!(dest.join("gleam").is_file());
    with_folder(&tools, || assert_eq!(crate::language::tool_path("gleam"), Some(dest.join("gleam"))));
    let refuse = |_: &str, _: &Path| -> Result<(), Failure> { fail("downloaded again") };
    install_into(&[&pinned_gleam(&sum)], &tools, &refuse).unwrap();
}

/// Saving, formatting, building, checking and a declared `gleam` command
/// stop with Install named when Solace's Gleam isn't installed, and the
/// `gleam` on PATH never runs (D-264).
#[test]
fn a_gleam_project_stops_without_solaces_gleam() {
    let s = crate::testing::project(&[("src/main.gleam", "pub fn main() { 1 }\n")]);
    let v: toml::Value = "[commands]\nsuite={run=[\"gleam\",\"test\"]}".parse().unwrap();
    let install = "`gleam` is not installed; install it with Install on Solace's checklist";
    let (errors, ran) = crate::testing::with_tools_elsewhere(|| {
        vec![
            s.submit_symbols(None, Some("main"), "pub fn main() { 2 }").unwrap_err().0,
            crate::testing::dispatch(&s, &v, &["build"], "").unwrap_err().0,
            crate::testing::dispatch(&s, &v, &["format"], "").unwrap_err().0,
            s.tool(&["check"]).unwrap_err().0,
            crate::testing::dispatch(&s, &v, &["run", "suite"], "").unwrap_err().0,
        ]
    });
    for e in &errors {
        assert!(e.starts_with("E6013") && e.contains(install), "{e}");
    }
    assert!(!ran, "no other gleam runs");
}

/// With Solace's Gleam installed but not its Erlang, a Gleam command on
/// the Erlang target stops before it starts, so no other `erl` runs.
#[test]
fn gleam_on_the_erlang_target_stops_without_solaces_erlang() {
    use std::os::unix::fs::PermissionsExt;
    let s = crate::testing::project(&[("src/main.gleam", "pub fn main() { 1 }\n")]);
    let v: toml::Value = "[commands]\nsuite={run=[\"gleam\",\"test\"]}".parse().unwrap();
    let solace_ran = s.root.join("solace-gleam-ran");
    let (err, ran) = crate::testing::with_tools_elsewhere(|| {
        let gleam = crate::tools::program_folder("gleam").unwrap().join("gleam");
        std::fs::create_dir_all(gleam.parent().unwrap()).unwrap();
        std::fs::write(&gleam, format!("#!/bin/sh\ntouch '{}'\n", solace_ran.display())).unwrap();
        std::fs::set_permissions(&gleam, std::fs::Permissions::from_mode(0o755)).unwrap();
        crate::testing::dispatch(&s, &v, &["run", "suite"], "").unwrap_err().0
    });
    assert_eq!(err, "E6013 `erl` is not installed; install it with Install on Solace's checklist");
    assert!(!ran && !solace_ran.exists(), "nothing runs");
}

/// A Gleam archive holding a stand-in `gleam` that runs `script`, and its checksum.
fn gleam_archive_running(dir: &Path, script: &str) -> (Vec<u8>, String) {
    use std::os::unix::fs::PermissionsExt;
    let src = dir.join("src");
    fs::create_dir_all(&src).unwrap();
    let gleam = src.join("gleam");
    fs::write(&gleam, script).unwrap();
    fs::set_permissions(&gleam, fs::Permissions::from_mode(0o755)).unwrap();
    let archive = dir.join("gleam.tar.gz");
    let ok = Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(&src).arg("gleam").status().unwrap().success();
    assert!(ok);
    let bytes = fs::read(&archive).unwrap();
    let sum = crate::sha256(&bytes);
    (bytes, sum)
}

#[test]
fn a_tool_that_does_not_start_is_not_installed() {
    let dir = Scratch::new();
    let (bytes, sum) = gleam_archive_running(&dir, "#!/bin/sh\necho 'version GLIBC_2.36 not found' >&2\nexit 1\n");
    let tools = dir.join("tools");
    let fetch = |_: &str, to: &Path| -> Result<(), Failure> { Ok(fs::write(to, &bytes)?) };
    let e = install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap_err();
    assert_eq!(e.0, "Gleam didn't start: version GLIBC_2.36 not found");
    assert_eq!(fs::read_dir(&tools).unwrap().count(), 0, "neither the install nor its download is left");
    with_folder(&tools, || assert_eq!(crate::language::tool_path("gleam"), None));
}

#[test]
fn an_installed_tool_that_does_not_start_is_installed_again() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new();
    let (bytes, sum) = gleam_archive(&dir);
    let tools = dir.join("tools");
    let gleam = install_folder(&tools, "gleam").join("gleam");
    fs::create_dir_all(gleam.parent().unwrap()).unwrap();
    fs::write(&gleam, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&gleam, fs::Permissions::from_mode(0o755)).unwrap();
    let fetch = |_: &str, to: &Path| -> Result<(), Failure> { Ok(fs::write(to, &bytes)?) };
    install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap();
    assert_eq!(fs::read_to_string(&gleam).unwrap(), "#!/bin/sh\necho gleam 1.19.2\n");
}

/// An Erlang archive holding a stand-in `bin/erl` that runs `script`, and its checksum.
fn erlang_archive_running(dir: &Path, script: &str) -> (Vec<u8>, String) {
    use std::os::unix::fs::PermissionsExt;
    let src = dir.join("src");
    let erl = src.join("bin").join("erl");
    fs::create_dir_all(erl.parent().unwrap()).unwrap();
    fs::write(&erl, script).unwrap();
    fs::set_permissions(&erl, fs::Permissions::from_mode(0o755)).unwrap();
    let archive = dir.join("erlang.tar.gz");
    assert!(Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(&src).arg("bin").status().unwrap().success());
    let bytes = fs::read(&archive).unwrap();
    let sum = crate::sha256(&bytes);
    (bytes, sum)
}

/// Erlang's normal build running `normal` and its static build running
/// `fallback`, and each one's archive by URL.
fn erlang_releases(dir: &Path, normal: &str, fallback: &str) -> (Vec<Release>, std::collections::HashMap<&'static str, Vec<u8>>) {
    let (normal_bytes, normal_sum) = erlang_archive_running(&dir.join("normal"), normal);
    let (static_bytes, static_sum) = erlang_archive_running(&dir.join("static"), fallback);
    let release = |url: &'static str, sha256: String, static_build: bool| Release {
        tool: "erlang",
        version: version("erlang"),
        systems: &[],
        url,
        sha256: sha256.leak(),
        static_build,
    };
    let normal_url = "https://example.invalid/erlang.tar.gz";
    let static_url = "https://example.invalid/erlang-static.tar.gz";
    let releases = vec![release(normal_url, normal_sum, false), release(static_url, static_sum, true)];
    (releases, [(normal_url, normal_bytes), (static_url, static_bytes)].into_iter().collect())
}

/// Installs `releases` into `tools` from `archives`: the result, and the URLs fetched.
fn install_erlang(
    releases: &[Release],
    archives: &std::collections::HashMap<&'static str, Vec<u8>>,
    tools: &Path,
) -> (Result<(), Failure>, Vec<String>) {
    let fetched = std::cell::RefCell::new(Vec::new());
    let fetch = |url: &str, to: &Path| -> Result<(), Failure> {
        fetched.borrow_mut().push(url.to_string());
        Ok(fs::write(to, &archives[url])?)
    };
    let releases: Vec<&Release> = releases.iter().collect();
    let result = install_into(&releases, tools, &fetch);
    (result, fetched.into_inner())
}

#[test]
fn an_erlang_that_does_not_start_gives_way_to_its_static_build() {
    let dir = Scratch::new();
    let (releases, archives) =
        erlang_releases(&dir, "#!/bin/sh\necho 'version GLIBC_2.36 not found' >&2\nexit 1\n", "#!/bin/sh\necho static\n");
    let tools = dir.join("tools");
    let (result, fetched) = install_erlang(&releases, &archives, &tools);
    result.unwrap();
    assert_eq!(fetched, [releases[0].url, releases[1].url]);
    with_folder(&tools, || {
        with_system(Some("x86_64-linux-gnu"), || {
            let erl = crate::language::tool_path("erl").expect("Erlang is installed");
            assert_eq!(fs::read_to_string(erl).unwrap(), "#!/bin/sh\necho static\n");
            assert!(static_erlang());
        })
    });
}

#[test]
fn an_erlang_that_starts_never_downloads_its_static_build() {
    let dir = Scratch::new();
    let (releases, archives) = erlang_releases(&dir, "#!/bin/sh\necho normal\n", "#!/bin/sh\necho static\n");
    let tools = dir.join("tools");
    let (result, fetched) = install_erlang(&releases, &archives, &tools);
    result.unwrap();
    assert_eq!(fetched, [releases[0].url]);
    with_folder(&tools, || {
        with_system(Some("x86_64-linux-gnu"), || {
            let erl = crate::language::tool_path("erl").expect("Erlang is installed");
            assert_eq!(fs::read_to_string(erl).unwrap(), "#!/bin/sh\necho normal\n");
            assert!(!static_erlang());
        })
    });
}

#[test]
fn an_erlang_whose_builds_both_fail_names_both_reasons_and_installs_nothing() {
    let dir = Scratch::new();
    let (releases, archives) = erlang_releases(
        &dir,
        "#!/bin/sh\necho 'version GLIBC_2.36 not found' >&2\nexit 1\n",
        "#!/bin/sh\necho 'Exec format error' >&2\nexit 1\n",
    );
    let tools = dir.join("tools");
    let (result, _) = install_erlang(&releases, &archives, &tools);
    assert_eq!(
        result.unwrap_err().0,
        "Erlang didn't start: version GLIBC_2.36 not found\nThe static Erlang build didn't start either: Exec format error"
    );
    assert_eq!(fs::read_dir(&tools).unwrap().count(), 0, "neither an install nor a download is left");
    with_folder(&tools, || with_system(Some("x86_64-linux-gnu"), || assert_eq!(crate::language::tool_path("erl"), None)));
}

#[test]
fn a_tool_that_started_is_not_run_again_until_it_changes() {
    let dir = Scratch::new();
    let runs = dir.join("runs");
    let script = format!("#!/bin/sh\necho run >> '{}'\necho gleam 1.19.2\n", runs.display());
    let (bytes, sum) = gleam_archive_running(&dir, &script);
    let tools = dir.join("tools");
    let fetch = |_: &str, to: &Path| -> Result<(), Failure> { Ok(fs::write(to, &bytes)?) };
    let count = || fs::read_to_string(&runs).unwrap().lines().count();
    install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap();
    install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap();
    assert_eq!(count(), 1, "the install's start check is remembered");
    fs::write(install_folder(&tools, "gleam").join("gleam"), format!("{script}# changed\n")).unwrap();
    install_into(&[&pinned_gleam(&sum)], &tools, &fetch).unwrap();
    assert_eq!(count(), 2, "a changed program is run again");
}

/// A command whose NIF didn't load says why when Solace's Erlang is the
/// static build, and is left as it was with the normal build.
#[test]
fn a_nif_that_does_not_load_names_the_static_build() {
    use std::os::unix::fs::PermissionsExt;
    let s = crate::testing::project(&[("src/main.gleam", "pub fn main() { 1 }\n")]);
    let v: toml::Value = "[commands]\nsuite={run=[\"gleam\",\"test\"]}".parse().unwrap();
    let dir = Scratch::new();
    let tools = dir.join("tools");
    let reply = |static_build: bool| {
        with_folder(&tools, || {
            with_system(Some("x86_64-linux-gnu"), || {
                for (program, script) in [
                    (
                        "gleam",
                        "#!/bin/sh\necho 'runtime error: Erlang error' >&2\necho 'A function was called but it did not exist.' >&2\nexit 1\n",
                    ),
                    ("erl", "#!/bin/sh\n"),
                ] {
                    let path = program_folder(program).unwrap().join(program);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(&path, script).unwrap();
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
                }
                let marker = install_folder(&tools, "erlang").join(STATIC_BUILD);
                if static_build {
                    fs::write(&marker, "").unwrap();
                } else {
                    let _ = fs::remove_file(&marker);
                }
                crate::testing::dispatch(&s, &v, &["run", "suite"], "").unwrap_or_else(|e| e.0)
            })
        })
    };
    let cause = "Solace is using the static Erlang build, which can't load C add-ons (NIFs).";
    let fallback = reply(true);
    assert!(fallback.contains("did not exist") && fallback.contains(cause), "{fallback}");
    let normal = reply(false);
    assert!(normal.contains("did not exist") && !normal.contains(cause), "{normal}");
}

/// Installs this computer's static Erlang and pinned Gleam into a scratch
/// tools folder, over the network, and runs a Gleam project's Erlang tests
/// with them; a NIF fails to load in the words `with_nif_cause` looks for.
#[test]
#[ignore = "downloads the pinned tools"]
fn the_static_erlang_runs_gleam_tests() {
    let dir = Scratch::new();
    let tools = dir.join("tools");
    let system = system().expect("a system Solace has downloads for");
    let erlang = static_release("erlang", &system).expect("a static Erlang for this system");
    install_into(&[erlang], &tools, &download).unwrap();
    install_into(&[release("gleam", &system).unwrap()], &tools, &download).unwrap();
    let s = crate::testing::project(&[
        ("src/app.gleam", "pub fn double(n: Int) -> Int { n * 2 }\n"),
        ("test/app_test.gleam", "import app\n\npub fn main() {\n  assert app.double(2) == 4\n}\n"),
    ]);
    with_folder(&tools, || {
        assert!(static_erlang());
        let (passed, output) = s.tool(&["test"]).unwrap();
        assert!(passed, "{output}");
        let nif = crate::testing::project(&[
            ("src/app.gleam", "@external(erlang, \"app_nif\", \"hello\")\npub fn hello() -> Int\n"),
            (
                "src/app_nif.erl",
                "-module(app_nif).\n-export([hello/0]).\n-on_load(init/0).\ninit() -> erlang:load_nif(\"/nonexistent/solace_nif\", 0).\nhello() -> erlang:nif_error(not_loaded).\n",
            ),
            ("test/app_test.gleam", "import app\n\npub fn main() {\n  assert app.hello() == 1\n}\n"),
        ]);
        let (passed, output) = nif.tool(&["test"]).unwrap();
        assert!(!passed);
        assert!(with_nif_cause(output).contains(NIF_CAUSE));
    });
}

#[test]
fn a_static_erlang_that_fails_to_download_names_both_reasons_and_installs_nothing() {
    let dir = Scratch::new();
    let (releases, archives) = erlang_releases(&dir, "#!/bin/sh\necho 'version GLIBC_2.36 not found' >&2\nexit 1\n", "#!/bin/sh\nexit 0\n");
    let tools = dir.join("tools");
    let fetch = |url: &str, to: &Path| -> Result<(), Failure> {
        if url == releases[1].url {
            return fail("curl: (6) Could not resolve host: github.com");
        }
        Ok(fs::write(to, &archives[url])?)
    };
    let releases: Vec<&Release> = releases.iter().collect();
    let e = install_into(&releases, &tools, &fetch).unwrap_err();
    assert_eq!(
        e.0,
        "Erlang didn't start: version GLIBC_2.36 not found\nCouldn't download Erlang: curl: (6) Could not resolve host: github.com"
    );
    assert_eq!(fs::read_dir(&tools).unwrap().count(), 0, "neither an install nor a download is left");
}
