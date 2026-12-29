#![cfg(test)]

#[cfg(unix)]
use async_trait::async_trait;
use fiote::tools::Registry;
#[cfg(unix)]
use fiote::{
    provider::{Message, Provider, Reply, ToolCall, ToolDefinition},
    runtime::run,
    tools::{RunCommand, Tool},
};
use serde_json::json;
#[cfg(unix)]
use tokio::sync::watch;

fn tools(root: &std::path::Path) -> Registry {
    let mut registry = Registry::default();
    registry.register_workspace(root).unwrap();
    registry
}

#[tokio::test]
async fn workspace_tools_read_write_edit_list_and_refuse_ambiguous_edits() {
    let root = tempfile::tempdir().unwrap();
    let registry = tools(root.path());
    assert_eq!(
        registry
            .run("write_file", json!({"path":"code.rs","content":"one one"}))
            .await["ok"],
        true
    );
    assert_eq!(
        registry
            .run(
                "edit_file",
                json!({"path":"code.rs","old_text":"one","new_text":"two"})
            )
            .await["ok"],
        false
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("code.rs")).unwrap(),
        "one one"
    );
    let edited = registry
        .run(
            "edit_file",
            json!({"path":"code.rs","old_text":"one","new_text":"two","replace_all":true}),
        )
        .await;
    assert_eq!(edited["result"]["replacements"], 2);
    let diff = edited["result"]["diff"].as_str().unwrap();
    assert!(diff.contains("--- a/code.rs"));
    assert!(diff.contains("-one one") && diff.contains("+two two"));
    assert_eq!(
        registry.run("read_file", json!({"path":"code.rs"})).await["result"]["content"],
        "two two"
    );
    assert_eq!(
        registry
            .run(
                "edit_file",
                json!({"path":"code.rs","old_text":"two two","new_text":"world"})
            )
            .await["ok"],
        true
    );
    assert_eq!(
        registry.run("list_directory", json!({"path":"."})).await["result"]["entries"][0]["name"],
        "code.rs"
    );
    assert_eq!(
        registry
            .run("create_file", json!({"path":"code.rs","content":"replace"}))
            .await["ok"],
        false
    );
}

#[cfg(unix)]
#[tokio::test]
async fn command_diff_starts_from_existing_workspace_contents() {
    let root = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(root.path())
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "--quiet"]);
    std::fs::write(root.path().join("source"), "original\n").unwrap();
    std::fs::write(root.path().join("untouched"), "original\n").unwrap();
    git(&["add", "source", "untouched"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.test",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "--quiet",
        "-m",
        "fixture",
    ]);
    std::fs::write(root.path().join("source"), "previous edit\n").unwrap();
    std::fs::write(root.path().join("untouched"), "unrelated edit\n").unwrap();
    let output = tools(root.path())
        .run(
            "run_command",
            json!({
                "command": "printf 'current edit\\n' > source; printf 'new file\\n' > new-file"
            }),
        )
        .await;
    let diff = output["result"]["diff"].as_str().unwrap();
    assert!(diff.contains("-previous edit") && diff.contains("+current edit"));
    assert!(diff.contains("+++ b/new-file") && diff.contains("+new file"));
    assert!(!diff.contains("original") && !diff.contains("untouched"));
}

#[tokio::test]
async fn workspace_file_tools_refuse_escape_and_limit_content_before_writing() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "outside").unwrap();
    let registry = tools(root.path());
    for path in ["../secret", "/etc/passwd", "nested/../secret"] {
        assert_eq!(
            registry.run("read_file", json!({"path":path})).await["ok"],
            false
        );
        assert_eq!(
            registry
                .run("write_file", json!({"path":path,"content":"changed"}))
                .await["ok"],
            false
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), root.path().join("escape")).unwrap();
        assert_eq!(
            registry
                .run("read_file", json!({"path":"escape/secret"}))
                .await["ok"],
            false
        );
        assert_eq!(
            registry
                .run(
                    "write_file",
                    json!({"path":"escape/secret","content":"changed"})
                )
                .await["ok"],
            false
        );
        assert_eq!(
            registry
                .run(
                    "edit_file",
                    json!({"path":"escape/secret","old_text":"outside","new_text":"changed"})
                )
                .await["ok"],
            false
        );
        assert_eq!(
            registry
                .run("list_directory", json!({"path":"escape"}))
                .await["ok"],
            false
        );
    }
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret")).unwrap(),
        "outside"
    );
    assert_eq!(
        registry
            .run(
                "write_file",
                json!({"path":"large","content":"x".repeat(1_048_577)})
            )
            .await["ok"],
        false
    );
    assert!(!root.path().join("large").exists());
    std::fs::write(root.path().join("large"), "x".repeat(1_048_577)).unwrap();
    assert_eq!(
        registry.run("read_file", json!({"path":"large"})).await["ok"],
        false
    );
    assert_eq!(
        registry
            .run(
                "read_file",
                json!({"path":"large","offset":1_048_575,"limit":1})
            )
            .await["result"],
        json!({"path":"large","offset":1_048_575,"next_offset":1_048_576,"total_bytes":1_048_577,"content":"x"})
    );
    std::fs::write(root.path().join("utf8"), "a💡b").unwrap();
    let page = registry
        .run("read_file", json!({"path":"utf8","limit":2}))
        .await;
    assert_eq!(page["result"]["content"], "a💡");
    assert_eq!(page["result"]["next_offset"], 5);
    std::fs::write(root.path().join("small"), "x".repeat(1024)).unwrap();
    assert_eq!(registry.run("edit_file", json!({"path":"small","old_text":"x","new_text":"x".repeat(2048),"replace_all":true})).await["ok"], false);
    assert_eq!(
        std::fs::metadata(root.path().join("small")).unwrap().len(),
        1024
    );
}

#[cfg(unix)]
struct CodingProvider;

#[cfg(unix)]
#[async_trait]
impl Provider for CodingProvider {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        assert_eq!(system, "Complete the requested coding task.");
        assert!(tools.iter().any(|tool| tool.name == "run_command"));
        let (name, arguments) = match messages.last().unwrap() {
            Message::User(_) => ("write_file", json!({"path":"Hello.txt","content":"hello"})),
            Message::Tool { name, result, .. } if name == "write_file" => {
                assert_eq!(result["ok"], true);
                (
                    "run_command",
                    json!({"command":"sed -i 's/hello/world/' Hello.txt"}),
                )
            }
            Message::Tool { name, result, .. } if name == "run_command" => {
                assert_eq!(result["result"]["exit_code"], 0);
                ("read_file", json!({"path":"Hello.txt"}))
            }
            Message::Tool { name, result, .. } if name == "read_file" => {
                assert_eq!(result["result"]["content"], "world");
                return Ok(Reply {
                    text: "Verified Hello.txt contains world.".into(),
                    ..Default::default()
                });
            }
            other => panic!("Unexpected message: {other:?}"),
        };
        Ok(Reply {
            calls: vec![ToolCall {
                id: format!("call-{}", messages.len()),
                name: name.into(),
                arguments,
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[cfg(unix)]
#[tokio::test]
async fn native_agent_codes_with_sed_and_verifies_the_actual_file() {
    let root = tempfile::tempdir().unwrap();
    let (_stop, receiver) = watch::channel(false);
    let result = run(
        &CodingProvider,
        "Complete the requested coding task.",
        vec![Message::User("Create Hello.txt containing world.".into())],
        &tools(root.path()),
        receiver,
    )
    .await
    .unwrap();
    assert_eq!(result, "Verified Hello.txt contains world.");
    assert_eq!(
        std::fs::read_to_string(root.path().join("Hello.txt")).unwrap(),
        "world"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn commands_keep_working_directories_separate_and_report_failure_and_bounded_output() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let original = std::env::current_dir().unwrap();
    let a = RunCommand::new(first.path()).unwrap();
    let b = RunCommand::new(second.path()).unwrap();
    let (left, right) = tokio::join!(
        a.run(json!({"command":"printf first > file; pwd"})),
        b.run(json!({"command":"printf second > file; pwd"}))
    );
    assert_eq!(
        left.unwrap()["stdout"].as_str().unwrap().trim(),
        first.path().to_str().unwrap()
    );
    assert_eq!(
        right.unwrap()["stdout"].as_str().unwrap().trim(),
        second.path().to_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(first.path().join("file")).unwrap(),
        "first"
    );
    assert_eq!(
        std::fs::read_to_string(second.path().join("file")).unwrap(),
        "second"
    );
    assert_eq!(std::env::current_dir().unwrap(), original);
    let failed = a
        .run(json!({"command":"printf failure >&2; exit 7"}))
        .await
        .unwrap();
    assert_eq!(failed["exit_code"], 7);
    assert_eq!(failed["success"], false);
    assert_eq!(failed["stderr"], "failure");
    let output = a
        .run(json!({"command":"head -c 200000 /dev/zero | tr '\\000' x"}))
        .await
        .unwrap();
    assert_eq!(output["stdout"].as_str().unwrap().len(), 32768);
    assert_eq!(output["stdout_truncated"], true);
}

#[cfg(unix)]
#[tokio::test]
async fn command_timeout_and_cancellation_stop_descendants() {
    let root = tempfile::tempdir().unwrap();
    let command = RunCommand::new(root.path()).unwrap();
    let result = command
        .run(json!({"command":"sleep 0.3; printf late > timeout-marker","timeout_ms":30}))
        .await
        .unwrap();
    assert_eq!(result["timed_out"], true);
    let mut pending =
        Box::pin(command.run(
            json!({"command":"printf ready > started; sleep 0.3; printf late > cancel-marker"}),
        ));
    tokio::select! {
        result = &mut pending => panic!("Unexpected completion: {result:?}"),
        _ = async {
            while !root.path().join("started").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        } => {}
    }
    drop(pending);
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(!root.path().join("timeout-marker").exists());
    assert!(!root.path().join("cancel-marker").exists());
}

#[cfg(unix)]
struct WaitingCommandProvider;

#[cfg(unix)]
struct VerboseCommandProvider;

#[cfg(unix)]
#[async_trait]
impl Provider for VerboseCommandProvider {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        let (name, arguments) = match messages.last().unwrap() {
            Message::User(_) => (
                "run_command",
                json!({"command":"head -c 40000 /dev/zero | tr '\\000' x; printf 'MIDDLE'; head -c 6000 /dev/zero | tr '\\000' y; printf 'LAST'; printf 'failure' >&2; exit 7"}),
            ),
            Message::Tool { name, result, .. } if name == "run_command" => {
                let command = &result["result"];
                assert_eq!(command["exit_code"], 7);
                assert_eq!(command["stderr"], "failure");
                let preview = command["stdout"].as_str().unwrap();
                assert!(preview.ends_with("LAST") && !preview.contains("MIDDLE"));
                assert_eq!(command["command_receipt"]["stdout_saved_bytes"], 46010);
                assert_eq!(result["context_truncated"], true);
                (
                    "read_tool_output",
                    json!({"receipt_id":command["command_receipt"]["receipt_id"],"part":"stdout","offset":40000,"limit":6}),
                )
            }
            Message::Tool { result, .. } => {
                assert_eq!(result["result"]["content"], "MIDDLE");
                assert_eq!(result["result"]["next_offset"], 40006);
                return Ok(Reply {
                    text: "Read the original command output".into(),
                    ..Default::default()
                });
            }
            other => panic!("Unexpected message: {other:?}"),
        };
        Ok(Reply {
            calls: vec![ToolCall {
                id: name.into(),
                name: name.into(),
                arguments,
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[cfg(unix)]
#[tokio::test]
async fn command_tail_is_inline_and_omitted_middle_can_be_read_without_rerunning() {
    let root = tempfile::tempdir().unwrap();
    let (_stop, receiver) = watch::channel(false);
    assert_eq!(
        run(
            &VerboseCommandProvider,
            "",
            vec![Message::User("Run the fixture".into())],
            &tools(root.path()),
            receiver
        )
        .await
        .unwrap(),
        "Read the original command output"
    );
}

#[cfg(unix)]
#[async_trait]
impl Provider for WaitingCommandProvider {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        Ok(Reply {
            calls: vec![ToolCall {
                id: "waiting-shell".into(),
                name: "run_command".into(),
                arguments: json!({"command":"printf ready > started; sleep 0.3; printf late > after-stop"}),
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_the_agent_cancels_a_running_shell_tool() {
    let root = tempfile::tempdir().unwrap();
    let registry = tools(root.path());
    let (stop, receiver) = watch::channel(false);
    let marker = root.path().join("started");
    let cancel = async {
        while !marker.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        stop.send(true).unwrap();
    };
    let turn = run(
        &WaitingCommandProvider,
        "Run the task.",
        vec![Message::User("Run a command.".into())],
        &registry,
        receiver,
    );
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(turn, cancel)
    })
    .await
    .unwrap();
    assert!(result.unwrap_err().contains("Stopped by you"));
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(!root.path().join("after-stop").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn command_can_await_long_build_watchers_without_model_polling() {
    let root = tempfile::tempdir().unwrap();
    let command = RunCommand::new(root.path()).unwrap();
    assert_eq!(
        command.definition().schema["properties"]["timeout_ms"]["maximum"],
        21_600_000
    );
    let result = command
        .run(json!({"command":"printf watched","timeout_ms":21_600_000}))
        .await
        .unwrap();
    assert_eq!(result["stdout"], "watched");
    assert_eq!(result["success"], true);
    assert!(
        command
            .run(json!({"command":"true","timeout_ms":21_600_001}))
            .await
            .is_err()
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn command_scope_separates_project_sibling_reads_and_unrestricted_writes() {
    use fiote::config::ProjectScope;
    use std::{fs, os::unix::fs::symlink};

    let parent = tempfile::tempdir().unwrap();
    let project = parent.path().join("a project");
    let sibling = parent.path().join("shared");
    let hidden = parent.path().join(".private");
    for directory in [&project, &sibling, &hidden] {
        fs::create_dir(directory).unwrap();
        fs::write(directory.join("value"), "original").unwrap();
    }
    fs::write(parent.path().join("outside"), "secret").unwrap();
    symlink(&sibling, project.join("linked")).unwrap();
    symlink(&hidden, parent.path().join("alias")).unwrap();
    let folder = RunCommand::new(&project).unwrap();
    let output = folder
        .run(json!({"command":r#"
        set -eu
        test "$HOME" = /tmp/.fiote-home
        test -z "${XDG_CONFIG_HOME-}${SSH_AUTH_SOCK-}${CARGO_HOME-}${OPENAI_API_KEY-}"
        test ! -e ../outside
        test ! -e ../shared/value
        test ! -e linked/value
        test ! -e ../.private/value
        printf scoped > value
        printf scratch > "$HOME/private"
        if printf forbidden > ../shared/value; then exit 1; fi
        if printf forbidden > linked/value; then exit 1; fi
    "#}))
        .await
        .unwrap();
    assert_eq!(output["success"], true, "{output}");
    assert_eq!(fs::read_to_string(project.join("value")).unwrap(), "scoped");
    let bypass = RunCommand::scoped(&project, ProjectScope::Bypass).unwrap();
    let output = bypass
        .run(json!({"command":r#"
        set -eu
        test "$(cat ../shared/value)" = original
        test ! -e ../outside
        test ! -e ../.private/value
        test ! -e ../alias/value
        if printf forbidden > ../shared/value; then exit 1; fi
        printf allowed > value
    "#}))
        .await
        .unwrap();
    assert_eq!(output["success"], true, "{output}");
    assert_eq!(
        fs::read_to_string(project.join("value")).unwrap(),
        "allowed"
    );
    assert_eq!(
        fs::read_to_string(sibling.join("value")).unwrap(),
        "original"
    );
    let full = RunCommand::scoped(&project, ProjectScope::Unrestricted).unwrap();
    let output = full
        .run(json!({"command":"printf full > ../shared/value"}))
        .await
        .unwrap();
    assert_eq!(output["success"], true);
    assert_eq!(fs::read_to_string(sibling.join("value")).unwrap(), "full");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn replacing_an_authorized_folder_cannot_redirect_an_isolated_command() {
    use std::{fs, os::unix::fs::symlink};

    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("project");
    let protected = parent.path().join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&protected).unwrap();
    let scoped = RunCommand::new(&root).unwrap();
    fs::rename(&root, parent.path().join("former")).unwrap();
    symlink(&protected, &root).unwrap();
    let output = scoped.run(json!({"command":"touch marker"})).await;
    assert!(output.is_err() || output.unwrap()["success"] == false);
    assert!(!protected.join("marker").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn scoped_shell_rejects_filesystem_root_without_running_the_requested_command() {
    let command = RunCommand::new(std::path::Path::new("/")).unwrap();
    let error = command
        .run(json!({"command":"printf must-not-run"}))
        .await
        .unwrap_err();
    assert!(error.contains("filesystem root"));
}
