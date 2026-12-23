//! The MCP tool `solace mcp` serves over stdio: one call's commands, their
//! replies, and the D-145/D-157 hints. It keeps the agent-facing layer apart
//! from the CLI (main.rs holds the rest).
use crate::{REASON, SHOWN};
use crate::cli::{batch, is_question, looks_like_code, panic_reply, read_hint, reset_after_panic, run_options};
use crate::failure::usage;
use crate::reads;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, Write};

#[cfg(test)] use crate::cli::with_root;
use crate::board::runs::strategy_context;
/// The one MCP tool `solace mcp` serves. A strategy run's agent only reads
/// and plans (D-93), so it is told only those commands.
pub(crate) fn tool_schema() -> Value {
    if crate::board::runs::notes_context().is_some() {
        return json!({
            "name": "solace",
            "description": concat!(
                "Draft the release notes for this run's release on the Build page. ",
                "Read code with `view`, `inspect`, `refs`, `find`, `grep`, `files` and `read` ",
                "(`--project <folder>` for a project below the root). ",
                "Save the finished draft with `notes draft`, its Markdown in `text`; ",
                "keep one entry per task as `[title](task:<id>)` under its feature's title."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "One command, e.g. `notes draft` or `view app.main`"},
                    "text": {"type": "string", "description": "The release notes as Markdown, for `notes draft`"}
                },
                "required": ["command"]
            }
        });
    }
    if crate::board::runs::system_review_context().is_some() {
        return json!({
            "name": "solace",
            "description": concat!(
                "Review the whole project for this run's review kinds; this run changes no code. ",
                "Read code with `view`, `inspect`, `refs`, `find`, `grep`, `files` and `read` ",
                "(`--project <folder>` for a project below the root). ",
                "An Error Logs review also reads Solace's error log with `review log [<groups>]` and ",
                "`review log show <group> [<numbers>]`, the open tasks with `review tasks [<numbers>]` and ",
                "`review tasks show <numbers>`, and the completed and canceled ones with `review tasks closed [<numbers>]` and ",
                "`review tasks closed show <numbers>`. ",
                "A Usage review also reads how Solace is used with `review usage [<numbers>]`, and the same task lists; ",
                "with too little to judge it finishes with `review findings --too-little-use`. ",
                "Finish with `review findings`, the findings as a JSON list in `text`: one object per finding ",
                "with `kind`, `title`, `body` and an optional `scope`, or `[]` for none."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "One command, e.g. `review findings` or `view app.main`"},
                    "text": {"type": "string", "description": "The findings as a JSON list, for `review findings`"}
                },
                "required": ["command"]
            }
        });
    }
    if crate::board::runs::design_context().is_some() {
        return json!({
            "name": "solace",
            "description": concat!(
                "Read this project's code, designs and plan with the human; this run changes no code. ",
                "A design change is checked and saved at once as a new version; read a design before changing it. ",
                "Read with `view`, `inspect`, `refs`, `find`, `grep`, `files`, `read`, `design list`, ",
                "`design show <id>` and `design schema`, ",
                "the plan and vision with `strategy list` and `strategy show <task|feature|milestone> <id>...` ",
                "(a task's notes with `strategy show note`, its run log with `strategy show run`), ",
                "and decisions with `grep` or `read` of `DECISIONS.md` ",
                "(`--project <folder>` for a project below the root); check a change with ",
                "`design check [<id>]`, alone or with reads; it saves nothing and replies with the first refusal ",
                "or a short outline. Propose a design change with ",
                "`design propose [<id>]`, alone in its call; it replies at once with the saved version. ",
                "reply with `design note`, ",
                "and keep waiting with `design wait`. Several reads go in one call, one per line, and run in order."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": concat!(
                            "One or more commands, one per line, e.g. `design show <id>` ",
                            "or `view app.main --project <folder>`"
                        )
                    },
                    "text": {
                        "type": "string",
                        "description": "The reply for `design note`; a `design check` or `design propose`'s operations as a JSON object"
                    }
                },
                "required": ["command"]
            }
        });
    }
    if strategy_context().is_some() {
        return json!({
            "name": "solace",
            "description": concat!(
                "Read this project's code and plan with the human; this run changes no code. ",
                "Read with `view`, `inspect`, `refs`, `find`, `grep`, `files`, `read`, `design list` and `design show <id>` ",
                "(`--project <folder>` for a project below the root); read the plan with ",
                "`strategy list [--archived]` and `strategy show <task|feature|milestone> <id>...` ",
                "(one id, or several in one reply) (a task's notes in full: ",
                "`strategy show note <task> <notes>`; a task's run log: ",
                "`strategy show run <task> <run> [<steps>|all]`, or `--failed` alone); propose a change with ",
                "`strategy task|feature|milestone [<id>]`, `strategy vision` or `strategy decision`, alone in its call; ",
                "reply with `strategy note`. Several reads go in one call, one per line, and run in order."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": concat!(
                            "One or more commands, one per line, e.g. `strategy show feature <id>` ",
                            "or `view app.main --project <folder>`"
                        )
                    },
                    "text": {
                        "type": "string",
                        "description": concat!(
                            "The reply for `strategy note`; a proposal's fields as a JSON object ",
                            "(`help strategy` lists them per kind); the new vision for `strategy vision`, ",
                            "or the entry for `strategy decision`"
                        )
                    }
                },
                "required": ["command"]
            }
        });
    }
    json!({
        "name": "solace",
        "description": concat!(
            "Read, change and test this project's code. In a board run, the brief holds the reply to ",
            "`session start --task`: start with the call its `Next:` line names; after a compaction ",
            "notice, ask with `session remember` for the task, its notes and what this run has done. ",
            "Elsewhere, start with `session start --task`: it lists the symbols most likely relevant, ",
            "the workflow and the commands. Several commands go in one call, one per line, and run in ",
            "order: put every independent read in the same call (`inspect a.f b.g --context`, then ",
            "`view c` on the next line), never one read per call, and never send a change alone: put ",
            "its check on the line after it (`test` after `submit`, `run <name>` after `write`). Keep ",
            "text between calls to a line or two: all of it is re-sent on every later call. Once the ",
            "work is done, stop: no recap and no repeated checks."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": concat!(
                        "One or more commands, one per line, e.g. ",
                        "`inspect checkout.pay tax.quote --context`, or `submit` then `test`"
                    )
                },
                "text": {
                    "type": "string",
                    "description": concat!(
                        "For submit: a patch (`*** Begin Patch` / `*** Update: <symbol or module>` / ",
                        "`@@` hunks) or new code in `text`; `command` holds only the command lines ",
                        "(`submit --project <folder>` then `test --project <folder>` for another ",
                        "project); for `write` with no path: a patch of files ",
                        "(`*** Update File: <path>`, `*** Add File: <path>`, `*** Delete File: <path>`); ",
                        "the task for `session start --task`; the record, note, summary or question for ",
                        "`work add` and `task note|done|ask|decision`"
                    )
                },
                "options": {"type": "array", "items": {"type": "string"}, "description": "2–4 options, for `task ask`"},
                "reason": {
                    "type": "string",
                    "description": concat!(
                        "For a settings `write` (solace.toml, AGENTS.md): why the change, ",
                        "shown with the question the human approves"
                    )
                },
                "old": {"type": "string", "description": "For `--replace`: the exact text that `text` replaces"}
            },
            "required": ["command"]
        }
    })
}

/// One `tools/call`: the commands, their replies, and the D-145/D-157 hints.
fn tool_call(msg: &Value, budget: usize, single_reads: &mut usize, run_reads: &mut Option<reads::Run>) -> Value {
    let args = &msg["params"]["arguments"];
    let parsed = parse_call(args);
    let call = parsed.as_ref().ok();
    let refusal = parsed.as_ref().err();
    let mut input = || match call.and_then(|c| c.text.as_ref()) {
        Some(t) => Ok(t.clone()),
        _ => usage("This command needs the new code in the `text` argument."),
    };
    // Several commands, one per line, run in order in one call.
    let command = call.map_or("", |c| c.command.as_str());
    let commands: Vec<&str> = command.lines().map(|c| c.trim()).filter(|c| !c.is_empty()).collect();
    let (mut out, mut is_error) = (String::new(), false);
    SHOWN.with(|s| *s.borrow_mut() = Some(HashSet::new()));
    if let Some(run) = run_reads.as_mut() {
        run.start_call();
    }
    REASON.with(|r| *r.borrow_mut() = call.and_then(|c| c.reason.as_deref()).filter(|r| !r.trim().is_empty()).map(str::to_owned));
    if let Some(why) = refusal {
        (out, is_error) = (format!("E7031 {why}; nothing in this call ran.\n"), true);
    }
    // A patch belongs in `text`; `command` holds the command that takes it.
    if patch_in_command(&commands) {
        let sent = commands
            .iter()
            .take_while(|c| !c.starts_with("*** Begin Patch"))
            .copied()
            .find(|c| matches!(c.split_whitespace().next(), Some("submit" | "write")));
        let shape = match sent {
            Some(c) => format!("`command`: `{c}`, `text`: the patch"),
            None => "`command`: `submit` or `write`, `text`: the patch".to_string(),
        };
        out = format!("the patch goes in `text`, not in `command`: {shape}; nothing in this call ran.\n");
        is_error = true;
    }
    // Code sent as command lines rather than in `text` (run 11): one error for the
    // call, and nothing runs.
    if !is_error && let Some(at) = commands.iter().position(|c| looks_like_code(c)) {
        let code = commands[at];
        let sent = commands[..at].iter().copied().find(|c| matches!(c.split_whitespace().next(), Some("probe" | "submit")));
        let shape = match sent {
            Some(c) => format!("`command`: `{c}`, `text`: the code"),
            None => "`command`: `probe` or `submit`, `text`: the code".to_string(),
        };
        out = format!("Not a command: {code}\nThis looks like code: {shape}; nothing in this call ran.\n");
        is_error = true;
    }
    // A shell suffix is not part of a Solace command: name it and run nothing.
    if !is_error && let Some(suffix) = commands.iter().find_map(|c| shell_suffix(c)) {
        out = format!("commands are not shell: drop `{suffix}`; nothing in this call ran.\n");
        is_error = true;
    }
    // A question is complete in itself: no note or other action beside it.
    if !is_error
        && commands.len() > 1
        && let Some(q) = commands.iter().find(|c| is_question(c))
    {
        out = format!(
            "E7017 `{q}` must be the only command in its call: put the explanation in the question \
            (`text`, or `reason` for a settings write), not in a note beside it; nothing in this call ran.\n"
        );
        is_error = true;
    }
    if !is_error {
        {
            let mut command = |words: &[String], left: usize| {
                let result =
                    run_options(words, &mut input, call.and_then(|c| c.old.as_deref()), left, call.map_or(&[], |c| c.options.as_slice()));
                if let Some(run) = run_reads.as_mut() {
                    run.end_command(words);
                }
                result
            };
            (out, is_error) = batch(&commands, budget, &mut command);
        }
    }
    if !is_error && commands.is_empty() {
        (out, is_error) = ("No command given. Send one command per line; `help` lists them.\n".to_string(), true);
    }
    let repairs: &[String] = call.map_or(&[], |c| c.repairs.as_slice());
    if !repairs.is_empty() {
        out = if out.is_empty() { repairs.join("\n") } else { format!("{}\n{out}", repairs.join("\n")) };
    }
    // D-157: each command updated the window; the run's reads are saved once.
    if let Some(run) = run_reads {
        run.end_call();
    }
    let hint = read_hint(single_reads, &commands, is_error);
    if !hint.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out += hint;
    out = with_stale_note(out, crate::store_write::stale_binary_notice());
    json!({"content": [{"type": "text", "text": out}], "isError": is_error})
}

/// One call's reply; a panic anywhere in it becomes the reply, so the tool
/// keeps serving (task:da797576d0cfaaac).
fn guarded(call: impl FnOnce() -> Value) -> Value {
    let reply = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)) {
        Ok(reply) => reply,
        Err(p) => {
            reset_after_panic();
            json!({"content": [{"type": "text", "text": panic_reply(&*p, None)}], "isError": true})
        }
    };
    crate::language::rust::clear_spans();
    reply
}

/// `solace mcp`: the same commands as one MCP tool over stdio, so an agent
/// can pass code without shell quoting and needs no shell at all.
pub(crate) fn mcp(budget: usize) {
    crate::store_write::capture_running_binary();
    let stdin = std::io::stdin();
    if let Some(line) = serve(stdin.lock(), std::io::stdout(), budget) {
        crate::board::runs::record_server_end(&line);
        crate::error_log::error("mcp.mcp", &line, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// task:da797576d0cfaaac: a panic outside a command line (the code check,
    /// the re-read hint) is an error reply too, and the tool keeps serving.
    #[test]
    fn a_panic_anywhere_in_the_call_is_an_error_reply() {
        let e = guarded(|| {
            let _: proc_macro2::TokenStream = "fn go() {}\n".parse().unwrap();
            panic!("boom");
        });
        assert_eq!(e["isError"], json!(true));
        assert_eq!(e["content"][0]["text"], json!("Solace hit an internal error: boom; nothing after it ran\n"));
        assert_eq!(crate::testing::rust_span_start(), "bytes(1..2)");
        // A call that doesn't panic is its own reply.
        let ok = guarded(|| json!({"content": [{"type": "text", "text": "fine"}], "isError": false}));
        assert_eq!((ok["isError"].clone(), ok["content"][0]["text"].clone()), (json!(false), json!("fine")));
    }

    #[test]
    fn no_command_is_an_error_reply() {
        for command in [json!(""), json!([]), json!([""]), json!(["  ", ""])] {
            let msg = json!({"params": {"arguments": {"command": command}}});
            let (mut reads, mut run) = (0, None);
            let out = tool_call(&msg, 10_000, &mut reads, &mut run);
            assert_eq!(out["isError"], json!(true));
            assert_eq!(out["content"][0]["text"], json!("No command given. Send one command per line; `help` lists them.\n"));
        }
    }

    #[test]
    fn a_patch_in_command_is_refused() {
        let msg = json!({"params": {"arguments": {"command": "*** Begin Patch\n*** Update: app.main\n*** End Patch"}}});
        let (mut reads, mut run) = (0, None);
        let out = tool_call(&msg, 10_000, &mut reads, &mut run);
        assert_eq!(out["isError"], json!(true));
        let expected = concat!(
            "the patch goes in `text`, not in `command`: ",
            "`command`: `submit` or `write`, `text`: the patch; nothing in this call ran.\n"
        );
        assert_eq!(out["content"][0]["text"], json!(expected));
    }

    #[test]
    fn a_shell_suffix_is_refused_once_with_its_text() {
        let msg = json!({"params": {"arguments": {"command": "view x 2>/dev/null || true\nview y | head"}}});
        let (mut reads, mut run) = (0, None);
        let out = tool_call(&msg, 10_000, &mut reads, &mut run);
        assert_eq!(out["isError"], json!(true));
        assert_eq!(out["content"][0]["text"], json!("commands are not shell: drop `2>/dev/null || true`; nothing in this call ran.\n"));
    }

    #[test]
    fn a_quoted_pipe_in_grep_still_runs() {
        let root = crate::testing::Scratch::new().with(&[("notes.md", "a|b\n")]);
        let msg = json!({"params": {"arguments": {"command": "grep \"a|b\" --in notes.md"}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        assert!(!out["content"][0]["text"].as_str().unwrap().contains("commands are not shell"), "{out}");
    }

    #[test]
    fn patch_in_command_is_told_from_a_plain_command() {
        assert!(patch_in_command(&["submit", "*** Begin Patch", "*** End Patch"]));
        assert!(!patch_in_command(&["submit", "*** Update: app.main"]));
    }

    #[test]
    fn shell_suffix_names_the_part_to_drop() {
        assert_eq!(shell_suffix("view x 2>/dev/null || true"), Some("2>/dev/null || true"));
        assert_eq!(shell_suffix("find x | head"), Some("| head"));
        assert_eq!(shell_suffix("make && test"), Some("&& test"));
        assert_eq!(shell_suffix("inspect a.B<'a>::f 2>/dev/null"), Some("2>/dev/null"));
    }

    #[test]
    fn shell_suffix_ignores_a_quoted_pipe() {
        assert_eq!(shell_suffix("grep \"a|b\" src"), None);
        assert_eq!(shell_suffix("find 'x || y'"), None);
    }

    #[test]
    fn shell_suffix_ignores_rust_angles() {
        assert_eq!(shell_suffix("inspect language::rust_refs.Refs<'a>::resolve"), None);
        assert_eq!(shell_suffix("inspect crate.<Failure as From<std::io::Error>>::from"), None);
        assert_eq!(shell_suffix("view crate.<S as From<&&str>>"), None);
        assert_eq!(shell_suffix("grep ->"), None);
        assert_eq!(shell_suffix("grep Vec<u8>"), None);
        assert_eq!(shell_suffix("grep a<b | head"), Some("| head"));
    }

    #[test]
    fn a_rust_name_with_angles_is_not_shell() {
        let root = crate::testing::Scratch::new();
        let msg = json!({"params": {"arguments": {"command": "inspect language::rust_refs.Refs<'a>::resolve"}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        assert!(!out["content"][0]["text"].as_str().unwrap().contains("commands are not shell"), "{out}");
    }

    #[test]
    fn a_patch_in_command_names_the_command_it_was_sent_with() {
        let command = "write --project solace-cli\n*** Begin Patch\n*** Update: app.main\n*** End Patch";
        let msg = json!({"params": {"arguments": {"command": command}}});
        let (mut reads, mut run) = (0, None);
        let out = tool_call(&msg, 10_000, &mut reads, &mut run);
        assert_eq!(out["isError"], json!(true));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("`command`: `write --project solace-cli`, `text`: the patch"), "{text}");
    }

    #[test]
    fn code_in_command_names_the_command_and_text() {
        let msg = json!({"params": {"arguments": {"command": "probe\nlet x = 1"}}});
        let (mut reads, mut run) = (0, None);
        let out = tool_call(&msg, 10_000, &mut reads, &mut run);
        assert_eq!(out["isError"], json!(true));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("`command`: `probe`, `text`: the code"), "{text}");
    }

    #[test]
    fn a_hunk_line_is_not_named_as_the_command() {
        let command = "*** Begin Patch\n*** Update: a.b\n@@ fn x\n-old\n+new\n*** End Patch";
        let msg = json!({"params": {"arguments": {"command": command}}});
        let (mut reads, mut run) = (0, None);
        let out = tool_call(&msg, 10_000, &mut reads, &mut run);
        assert_eq!(out["isError"], json!(true));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("`command`: `submit` or `write`, `text`: the patch"), "{text}");
        assert!(!text.contains("@@"), "{text}");
    }

    #[test]
    fn code_before_a_command_is_not_named_as_the_command() {
        let msg = json!({"params": {"arguments": {"command": "let x = 1\nprobe"}}});
        let (mut reads, mut run) = (0, None);
        let out = tool_call(&msg, 10_000, &mut reads, &mut run);
        assert_eq!(out["isError"], json!(true));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("`command`: `probe` or `submit`, `text`: the code"), "{text}");
        assert!(!text.contains("`command`: `let"), "{text}");
    }

    #[test]
    fn a_trait_impl_name_is_not_shell() {
        let root = crate::testing::Scratch::new();
        let msg = json!({"params": {"arguments": {"command": "view crate.<Failure as From<std::io::Error>>::from"}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("commands are not shell"), "{out}");
        assert!(!text.contains("Not a command"), "{out}");
    }

    /// The handshake answers without loading the run's reads.
    #[test]
    fn the_handshake_answers_without_loading_the_reads() {
        let (mut single_reads, mut run_reads) = (0, None);
        let init = dispatch(
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
            10_000,
            &mut single_reads,
            &mut run_reads,
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "solace");
        let list = dispatch(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), 10_000, &mut single_reads, &mut run_reads).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "solace");
        assert!(run_reads.is_none());
    }

    /// Parses that run outside `batch` in a call that succeeds must not grow the
    /// span table for the next call.
    #[test]
    fn a_successful_call_leaves_no_parser_spans() {
        let ok = guarded(|| {
            let _: proc_macro2::TokenStream = "fn go() {}\n".parse().unwrap();
            json!({"content": [{"type": "text", "text": "fine"}], "isError": false})
        });
        assert_eq!(ok["isError"], json!(false));
        assert_eq!(crate::testing::rust_span_start(), "bytes(1..2)");
    }

    /// A lost stdout ends the server with the reason and the call's command.
    #[test]
    fn a_lost_stdout_names_the_reason_and_command() {
        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        struct ClosedOnFlush;
        impl std::io::Write for ClosedOnFlush {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}});
        let input = || std::io::Cursor::new(format!("{init}\n"));
        assert_eq!(serve(input(), Closed, 10_000), Some("solace mcp: stdout closed".to_string()));
        assert_eq!(serve(input(), ClosedOnFlush, 10_000), Some("solace mcp: stdout closed".to_string()));
        let call = json!({"method":"tools/call","params":{"arguments":{"command":"drafts drop 1\nsubmit --imports lockdown::paths"}}});
        assert_eq!(call_command(&call).as_deref(), Some("drafts drop 1; submit --imports lockdown::paths"));
        let end = server_end("stdout closed", call_command(&call).as_deref());
        assert_eq!(end, "solace mcp: stdout closed while running drafts drop 1; submit --imports lockdown::paths");
        assert_eq!(call_command(&init), None);
    }

    /// A stdin read error is logged; closing stdin is the normal end.
    #[test]
    fn a_stdin_read_error_is_logged_and_eof_is_silent() {
        let bad = std::io::Cursor::new(vec![0xff, b'\n']);
        assert_eq!(serve(bad, Vec::new(), 10_000), Some("solace mcp: stdin read failed: stream did not contain valid UTF-8".to_string()));
        assert_eq!(serve(std::io::Cursor::new(""), Vec::new(), 10_000), None);
    }

    /// A malformed line gets the JSON-RPC parse error, not a silent drop.
    #[test]
    fn a_malformed_line_gets_a_parse_error_reply() {
        let mut out = Vec::new();
        assert_eq!(serve(std::io::Cursor::new("{not json\n"), &mut out, 10_000), None);
        let reply: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(reply["jsonrpc"], json!("2.0"));
        assert_eq!(reply["id"], Value::Null);
        assert_eq!(reply["error"]["code"], json!(-32700));
    }

    /// The next reply after a rebuild says the running copy is old.
    #[test]
    fn a_stale_binary_note_follows_the_reply() {
        assert_eq!(with_stale_note("Saved.".into(), Some("old copy\n")), "Saved.\nold copy\n");
        assert_eq!(with_stale_note("Saved.\n".into(), None), "Saved.\n");
    }

    #[test]
    fn options_sent_as_a_json_string_are_repaired() {
        let project = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n"), ("notes.md", "a\n")]);
        let msg = json!({"params": {"arguments": {"command": "read notes.md", "options": "[\"A\",\"B\"]"}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&project.root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        assert_eq!(out["isError"], json!(false));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("repaired: options was a JSON string; send an array (R7001)"), "{text}");
    }

    #[test]
    fn text_sent_as_an_object_is_serialized_for_a_json_command() {
        let args = json!({"command": "strategy task", "text": {"title": "T"}});
        let call = parse_call(&args).unwrap();
        assert_eq!(call.text.as_deref(), Some(r#"{"title":"T"}"#));
        assert_eq!(call.repairs, vec!["repaired: text was an object; send JSON text (R7001)".to_string()]);
        let project = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n")]);
        let msg = json!({"params": {"arguments": args}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&project.root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("repaired: text was an object; send JSON text (R7001)"), "{text}");
        assert!(!text.contains("This command needs the new code in the `text` argument."), "{text}");
        assert!(!text.contains("needs the proposal in `text`"), "{text}");
    }

    #[test]
    fn a_one_item_list_where_a_string_belongs_is_unwrapped() {
        for (name, value, expected) in
            [("text", json!(["view app"]), "view app"), ("old", json!(["old text"]), "old text"), ("reason", json!(["why"]), "why")]
        {
            let mut args = json!({"command": "view app"});
            args[name] = value;
            let call = parse_call(&args).unwrap();
            let got = match name {
                "text" => call.text.as_deref(),
                "old" => call.old.as_deref(),
                _ => call.reason.as_deref(),
            };
            assert_eq!(got, Some(expected));
            assert_eq!(call.repairs, vec![format!("repaired: {name} was a one-item list; send a string (R7001)")]);
        }
    }

    #[test]
    fn a_command_list_is_joined_into_lines() {
        let args = json!({"command": ["read notes.md", "read notes.md"]});
        let call = parse_call(&args).unwrap();
        assert_eq!(call.command, "read notes.md\nread notes.md");
        assert_eq!(call.repairs, vec!["repaired: command was a list; send one string of lines (R7001)".to_string()]);
        let msg = json!({"method": "tools/call", "params": {"arguments": args}});
        assert_eq!(call_command(&msg).as_deref(), Some("read notes.md; read notes.md"));
        let project = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n"), ("notes.md", "a\n")]);
        let msg = json!({"params": {"arguments": {"command": ["read notes.md"]}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&project.root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        assert_eq!(out["isError"], json!(false));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("repaired: command was a list; send one string of lines (R7001)"), "{text}");
    }

    #[test]
    fn a_wrong_type_argument_is_refused_by_name_and_expected_type() {
        for (name, value, expected) in [
            ("command", json!(42), "a string"),
            ("text", json!(42), "a string"),
            ("text", json!({"title": "T"}), "a string"),
            ("old", json!(42), "a string"),
            ("reason", json!(42), "a string"),
            ("options", json!(42), "an array of strings"),
            ("options", json!("[1,2]"), "an array of strings"),
            ("options", json!("{}"), "an array of strings"),
        ] {
            let mut args = if name == "command" { json!({}) } else { json!({"command": "read notes.md"}) };
            args[name] = value;
            let msg = json!({"params": {"arguments": args}});
            let (mut reads, mut run) = (0, None);
            let out = tool_call(&msg, 10_000, &mut reads, &mut run);
            assert_eq!(out["isError"], json!(true));
            let text = out["content"][0]["text"].as_str().unwrap();
            assert!(text.contains("E7031") && text.contains(&format!("`{name}`")) && text.contains(expected), "{name}: {text}");
            assert!(text.contains("nothing in this call ran"), "{name}: {text}");
        }
    }

    #[test]
    fn a_correct_call_is_unchanged() {
        let project = crate::testing::project(&[("src/app.gleam", "pub fn main() { 1 }\n"), ("notes.md", "a\n")]);
        let msg = json!({"params": {"arguments": {"command": "read notes.md"}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&project.root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        assert_eq!(out["isError"], json!(false));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("repaired:") && !text.contains("E7031"), "{text}");
    }

    #[test]
    fn a_quoted_file_name_with_a_space_is_one_path() {
        let p = crate::testing::project(&[("a b.md", "old\n")]);
        let command = concat!(
            "read \"a b.md\"\n",
            "write \"a b.md\"\n",
            "read \"a b.md\"\n",
            "files \"a b.md\"\n",
            "grep needle --in \"a b.md\"\n",
            "move \"a b.md\" \"c d.md\"\n",
            "read \"c d.md\"\n",
            "remove \"c d.md\""
        );
        let msg = json!({"params": {"arguments": {"command": command, "text": "needle\n"}}});
        let (mut reads, mut run) = (0, None);
        let out = with_root(&p.root, || tool_call(&msg, 10_000, &mut reads, &mut run));
        let text = out["content"][0]["text"].as_str().unwrap();
        assert_eq!(out["isError"], json!(false), "{text}");
        assert!(text.contains("needle"), "{text}");
        assert!(text.contains("Moved a b.md to c d.md"), "{text}");
        assert!(text.contains("Removed c d.md"), "{text}");
    }

    /// Input with no data yet is waited for, and a line it cuts anywhere, even
    /// inside a character, is answered once and whole.
    #[test]
    fn input_with_no_data_yet_is_waited_for() {
        let no_data = || Err(std::io::ErrorKind::WouldBlock.into());
        let line = "{\"jsonrpc\":\"2.0\",\"id\":\"é\",\"method\":\"initialize\",\"params\":{}}\n".as_bytes();
        let inside_character = line.iter().position(|b| *b == 0xc3).unwrap() + 1;
        for cut in [0, 10, inside_character, line.len() - 1, line.len()] {
            let (start, rest) = line.split_at(cut);
            let mut arrivals = std::collections::VecDeque::from([no_data(), no_data(), no_data()]);
            if !start.is_empty() {
                arrivals.push_front(Ok(start.to_vec()));
            }
            if !rest.is_empty() {
                arrivals.push_back(Ok(rest.to_vec()));
            }
            let mut output = Vec::new();
            assert_eq!(serve(std::io::BufReader::new(arriving(arrivals)), &mut output, 10_000), None, "cut at {cut}");
            let replies: Vec<Value> = output.lines().map(|reply| serde_json::from_str(&reply.unwrap()).unwrap()).collect();
            assert_eq!(replies.len(), 1, "cut at {cut}: {replies:?}");
            assert_eq!(replies[0]["id"], "é", "cut at {cut}");
            assert!(replies[0]["result"].is_object(), "cut at {cut}: {replies:?}");
        }
    }

    /// A read that fails for any reason but missing data ends the server, even
    /// inside a line.
    #[test]
    fn a_failed_read_ends_the_server_with_its_reason() {
        let arrivals = [Ok(b"{\"id\"".to_vec()), Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "pipe lost"))];
        let mut output = Vec::new();
        let end = serve(std::io::BufReader::new(arriving(arrivals.into())), &mut output, 10_000);
        assert_eq!(end, Some("solace mcp: stdin read failed: pipe lost".to_string()));
        assert!(output.is_empty());
    }

    /// Waiting for input asks for it a few times, not continuously.
    #[test]
    fn waiting_for_input_pauses_between_reads() {
        struct EmptyUntil(std::time::Instant, usize);
        impl std::io::Read for EmptyUntil {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                self.1 += 1;
                if std::time::Instant::now() < self.0 { Err(std::io::ErrorKind::WouldBlock.into()) } else { Ok(0) }
            }
        }
        let closes = std::time::Instant::now() + std::time::Duration::from_millis(200);
        let mut input = std::io::BufReader::new(EmptyUntil(closes, 0));
        assert_eq!(serve(&mut input, Vec::new(), 10_000), None);
        let reads = input.get_ref().1;
        assert!((2..=25).contains(&reads), "{reads} reads");
    }

    /// Input that arrives one read at a time, then closes.
    fn arriving(arrivals: std::collections::VecDeque<std::io::Result<Vec<u8>>>) -> impl std::io::Read {
        struct Arrivals(std::collections::VecDeque<std::io::Result<Vec<u8>>>);
        impl std::io::Read for Arrivals {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let Some(arrival) = self.0.pop_front() else { return Ok(0) };
                let bytes = arrival?;
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
        }
        Arrivals(arrivals)
    }
}

/// Whether the command lines hold a patch, which belongs in `text`.
fn patch_in_command(lines: &[&str]) -> bool {
    lines.iter().any(|line| line.starts_with("*** Begin Patch"))
}

/// The shell part of a command line: its first unquoted redirect or operator,
/// through the end of the line. `None` when the line is a plain Solace command.
fn shell_suffix(line: &str) -> Option<&str> {
    let (suffix, depth) = shell_suffix_pass(line, true);
    if suffix.is_none() && depth > 0 { shell_suffix_pass(line, false).0 } else { suffix }
}

/// One scan for `shell_suffix`; an unbalanced `<` is retried without angle
/// tracking, so a comparison is not mistaken for a trait impl.
fn shell_suffix_pass(line: &str, track_angles: bool) -> (Option<&str>, usize) {
    let bytes = line.as_bytes();
    let mut quote = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match quote {
            Some(q) if bytes[i] == q => quote = None,
            Some(_) => {}
            None => match bytes[i] {
                b'"' => quote = Some(b'"'),
                b'\'' if line[i + 1..].contains('\'') => quote = Some(b'\''),
                b'|' if depth == 0 => return (Some(&line[i..]), depth),
                b'&' if depth == 0 && bytes.get(i + 1) == Some(&b'&') => return (Some(&line[i..]), depth),
                b'2' if depth == 0 && bytes.get(i + 1) == Some(&b'>') && (i == 0 || bytes[i - 1].is_ascii_whitespace()) => {
                    return (Some(&line[i..]), depth);
                }
                b'<' if i == 0 || bytes[i - 1].is_ascii_whitespace() => return (Some(&line[i..]), depth),
                b'>' if depth == 0 && (i == 0 || bytes[i - 1].is_ascii_whitespace()) => return (Some(&line[i..]), depth),
                b'<' if track_angles => depth += 1,
                b'>' if track_angles && depth > 0 => depth -= 1,
                _ => {}
            },
        }
        i += 1;
    }
    (None, depth)
}

/// One MCP message's reply; `None` when no reply is due. The handshake answers
/// before the run's reads are loaded: only `tools/call` needs them.
fn dispatch(msg: &Value, budget: usize, single_reads: &mut usize, run_reads: &mut Option<Option<reads::Run>>) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let reply = match msg["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "solace", "version": env!("CARGO_PKG_VERSION")}
            }
        }),
        "tools/list" => json!({"jsonrpc": "2.0", "id": id, "result": {"tools": [tool_schema()]}}),
        "tools/call" => {
            let result = guarded(|| {
                let run_reads = run_reads.get_or_insert_with(reads::Run::load);
                tool_call(msg, budget, single_reads, run_reads)
            });
            json!({"jsonrpc": "2.0", "id": id, "result": result})
        }
        "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
        _ => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}}),
    };
    Some(reply)
}

/// Serves MCP messages until stdin closes; any other ending gives the line to
/// log, naming the call whose reply could not be delivered.
fn serve(mut input: impl BufRead, mut output: impl Write, budget: usize) -> Option<String> {
    let mut single_reads = 0;
    // A harness takes its tool list once at startup. Answer the handshake
    // before touching the store: `tools/call` is the first thing that needs
    // the run's reads.
    let mut run_reads: Option<Option<reads::Run>> = None;
    loop {
        let line = match next_line(&mut input) {
            Ok(Some(line)) => line,
            Ok(None) => return None,
            Err(e) => return Some(server_end(&format!("stdin read failed: {e}"), None)),
        };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            let error = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}});
            if send_reply(&mut output, &error).is_err() {
                return Some(server_end("stdout closed", None));
            }
            continue;
        };
        let command = call_command(&msg);
        if let Some(reply) = dispatch(&msg, budget, &mut single_reads, &mut run_reads) {
            if send_reply(&mut output, &reply).is_err() {
                return Some(server_end("stdout closed", command.as_deref()));
            }
        }
    }
}

/// The command lines of a `tools/call`, flattened to one line for the run log.
fn call_command(msg: &Value) -> Option<String> {
    if msg["method"].as_str() != Some("tools/call") {
        return None;
    }
    let command = match &msg["params"]["arguments"]["command"] {
        Value::String(command) => command.clone(),
        Value::Array(items) => items.iter().map(Value::as_str).collect::<Option<Vec<_>>>()?.join("\n"),
        _ => return None,
    };
    let lines: Vec<&str> = command.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    (!lines.is_empty()).then(|| lines.join("; "))
}

/// The run log's line for a server that did not end because stdin closed.
fn server_end(reason: &str, command: Option<&str>) -> String {
    match command {
        Some(command) => format!("solace mcp: {reason} while running {command}"),
        None => format!("solace mcp: {reason}"),
    }
}

/// Writes one reply, failing when stdout can no longer take it.
fn send_reply(output: &mut impl Write, reply: &Value) -> std::io::Result<()> {
    writeln!(output, "{reply}")?;
    output.flush()
}

/// Appends the one-time note that the running program predates a rebuild.
fn with_stale_note(mut out: String, note: Option<&str>) -> String {
    if let Some(note) = note {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(note);
    }
    out
}

/// One `tools/call`'s arguments after the wrong-type repairs with one meaning.
struct Call {
    command: String,
    text: Option<String>,
    old: Option<String>,
    reason: Option<String>,
    options: Vec<String>,
    repairs: Vec<String>,
}

/// Reads a call's arguments, repairing only a wrong type with one meaning.
/// Every other wrong type is refused with its name and the type expected.
fn parse_call(args: &Value) -> Result<Call, String> {
    let mut repairs = Vec::new();
    let command = command_arg(args, &mut repairs)?;
    let text = text_arg(args, command_expects_json(&command), &mut repairs)?;
    let old = string_arg(args, "old", &mut repairs)?;
    let reason = string_arg(args, "reason", &mut repairs)?;
    let options = options_arg(args, &mut repairs)?;
    Ok(Call { command, text, old, reason, options, repairs })
}

/// Whether a command takes a JSON object as its `text`.
fn command_expects_json(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.windows(2).any(|pair| pair[0] == "strategy" && matches!(pair[1], "task" | "feature" | "milestone"))
}

fn command_arg(args: &Value, repairs: &mut Vec<String>) -> Result<String, String> {
    let value = &args["command"];
    if value.is_null() {
        return Ok(String::new());
    }
    if let Some(command) = value.as_str() {
        return Ok(command.to_string());
    }
    if let Some(items) = value.as_array() {
        let Some(lines) = strings(items) else {
            return Err("`command` must be a string or a list of strings".to_string());
        };
        let joined = lines.join("\n");
        if joined.lines().any(|line| !line.trim().is_empty()) {
            repairs.push("repaired: command was a list; send one string of lines (R7001)".to_string());
        }
        return Ok(joined);
    }
    Err("`command` must be a string".to_string())
}

fn string_arg(args: &Value, name: &str, repairs: &mut Vec<String>) -> Result<Option<String>, String> {
    let value = &args[name];
    if value.is_null() {
        return Ok(None);
    }
    if let Some(text) = value.as_str() {
        return Ok(Some(text.to_string()));
    }
    if let Some(items) = value.as_array()
        && let [only] = items.as_slice()
        && let Some(text) = only.as_str()
    {
        repairs.push(format!("repaired: {name} was a one-item list; send a string (R7001)"));
        return Ok(Some(text.to_string()));
    }
    Err(format!("`{name}` must be a string"))
}

fn text_arg(args: &Value, json: bool, repairs: &mut Vec<String>) -> Result<Option<String>, String> {
    let value = &args["text"];
    if value.is_null() || value.as_str().is_some() {
        return Ok(value.as_str().map(String::from));
    }
    if let Some(items) = value.as_array()
        && let [only] = items.as_slice()
        && let Some(text) = only.as_str()
    {
        repairs.push("repaired: text was a one-item list; send a string (R7001)".to_string());
        return Ok(Some(text.to_string()));
    }
    if json && value.is_object() {
        repairs.push("repaired: text was an object; send JSON text (R7001)".to_string());
        return Ok(Some(value.to_string()));
    }
    Err("`text` must be a string".to_string())
}

fn options_arg(args: &Value, repairs: &mut Vec<String>) -> Result<Vec<String>, String> {
    let value = &args["options"];
    if value.is_null() {
        return Ok(Vec::new());
    }
    if let Some(items) = value.as_array() {
        return strings(items).ok_or_else(|| "`options` must be an array of strings".to_string());
    }
    if let Some(text) = value.as_str() {
        let parsed: Value = serde_json::from_str(text).map_err(|_| "`options` must be an array of strings".to_string())?;
        let Some(items) = parsed.as_array() else {
            return Err("`options` must be an array of strings".to_string());
        };
        let options = strings(items).ok_or_else(|| "`options` must be an array of strings".to_string())?;
        repairs.push("repaired: options was a JSON string; send an array (R7001)".to_string());
        return Ok(options);
    }
    Err("`options` must be an array of strings".to_string())
}

fn strings(items: &[Value]) -> Option<Vec<String>> {
    items.iter().map(|item| item.as_str().map(String::from)).collect()
}

/// How long to wait before asking again for input that has no data yet.
const INPUT_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);

/// The next line of `input` without its line break, or `None` once it closes.
/// Another process holding the same pipe can make reads fail instead of
/// waiting, so that failure is waited out. The line stays bytes until it is
/// whole: `read_line` drops a character that has only partly arrived.
fn next_line(input: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    while let Err(e) = input.read_until(b'\n', &mut line) {
        if e.kind() != std::io::ErrorKind::WouldBlock {
            return Err(e);
        }
        std::thread::sleep(INPUT_PAUSE);
    }
    line.as_slice().lines().next().transpose()
}
