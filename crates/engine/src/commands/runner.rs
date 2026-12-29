use std::{sync::OnceLock, time::Duration};

use nucleus::command::{Command, CommandResponse};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

static CHILD_ENV: OnceLock<fn(&mut std::process::Command)> = OnceLock::new();

pub fn set_child_env(hook: fn(&mut std::process::Command)) -> bool {
    CHILD_ENV.set(hook).is_ok()
}

async fn output(mut reader: impl AsyncRead + Unpin, unlimited: bool) -> Result<String, String> {
    const OUTPUT_LIMIT: usize = 65_536;
    const TRUNCATED: &str = "\n[Output truncated]\n";
    let mut bytes = Vec::new();
    (&mut reader)
        .take((OUTPUT_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| error.to_string())?;
    let truncated = bytes.len() > OUTPUT_LIMIT;
    if truncated {
        if !unlimited {
            return Err("Command output exceeded 64 KiB per stream".into());
        }
        tokio::io::copy(&mut reader, &mut tokio::io::sink())
            .await
            .map_err(|error| error.to_string())?;
        bytes.truncate(OUTPUT_LIMIT - TRUNCATED.len());
        if let Err(error) = std::str::from_utf8(&bytes)
            && error.error_len().is_none()
        {
            bytes.truncate(error.valid_up_to());
        }
    }
    let mut text =
        String::from_utf8(bytes).map_err(|_| "Command output is not valid UTF-8".to_owned())?;
    if truncated {
        text.push_str(TRUNCATED);
    }
    Ok(text)
}

pub(super) async fn run(
    configuration: &Command,
    directory: Option<&std::path::Path>,
    unlimited: bool,
) -> CommandResponse {
    run_with_timeout(
        configuration,
        (!unlimited).then_some(Duration::from_secs(30)),
        directory,
    )
    .await
}

async fn run_with_timeout(
    configuration: &Command,
    timeout: Option<Duration>,
    directory: Option<&std::path::Path>,
) -> CommandResponse {
    run_with_input(configuration, timeout, directory, None).await
}

async fn script_file(script: &str) -> std::io::Result<tempfile::TempPath> {
    let (file, path) = tempfile::NamedTempFile::new()?.into_parts();
    let mut file = tokio::fs::File::from_std(file);
    file.write_all(script.as_bytes()).await?;
    file.flush().await?;
    Ok(path)
}

pub(super) async fn run_with_input(
    configuration: &Command,
    timeout: Option<Duration>,
    directory: Option<&std::path::Path>,
    input: Option<&[u8]>,
) -> CommandResponse {
    let failure = |stderr: String| CommandResponse {
        command: String::new(),
        ok: false,
        stdout: String::new(),
        stderr,
    };
    let path;
    let mut command = match configuration {
        Command::Shell { script } => {
            let mut command = tokio::process::Command::new("sh");
            if script.len() > 64 * 1024 {
                path = match script_file(script).await {
                    Ok(path) => path,
                    Err(error) => return failure(error.to_string()),
                };
                command.arg(path.as_os_str());
            } else {
                command.arg("-c").arg(script);
            }
            command
        }
        Command::Process { program, arguments } => {
            let mut command = tokio::process::Command::new(program);
            command.args(arguments);
            command
        }
    };
    if let Some(hook) = CHILD_ENV.get() {
        hook(command.as_std_mut());
    }
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    if timeout.is_none() {
        command.env("LINCE_COMMAND_UNLIMITED", "1");
    } else {
        command.env_remove("LINCE_COMMAND_UNLIMITED");
    }
    if input.is_some() {
        command.stdin(std::process::Stdio::piped());
    }
    command
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "linux")]
    command.process_group(0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return failure(error.to_string()),
    };
    #[cfg(target_os = "linux")]
    let _group = CommandGroup(
        child
            .id()
            .and_then(|pid| rustix::process::Pid::from_raw(pid as i32)),
    );
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take();
    let collect = async {
        tokio::try_join!(
            output(stdout, timeout.is_none()),
            output(stderr, timeout.is_none()),
            async { child.wait().await.map_err(|error| error.to_string()) },
            async move {
                if let Some(input) = input {
                    let mut pipe = stdin.ok_or("Missing command input pipe")?;
                    pipe.write_all(input).await.map_err(|e| e.to_string())?;
                    pipe.shutdown().await.map_err(|e| e.to_string())?;
                }
                Ok::<(), String>(())
            },
        )
    };
    let result = match timeout {
        Some(timeout) => tokio::time::timeout(timeout, collect)
            .await
            .map_err(|_| format!("Command exceeded {} ms", timeout.as_millis()))
            .and_then(|result| result),
        None => collect.await,
    };
    match result {
        Ok((stdout, stderr, status, ())) => CommandResponse {
            command: String::new(),
            ok: status.success(),
            stdout,
            stderr: if status.success() || !stderr.is_empty() {
                stderr
            } else {
                format!("Command exited with {status}")
            },
        },
        Err(error) => {
            let _ = child.kill().await;
            failure(error)
        }
    }
}

#[cfg(target_os = "linux")]
struct CommandGroup(Option<rustix::process::Pid>);

#[cfg(target_os = "linux")]
impl Drop for CommandGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn large_shell_scripts_leave_stdin_free_and_remove_the_private_file() {
        let script = format!(
            "#{}\nread -r line\nprintf '%s' \"$line\"\nprintf '%s' \"$0\" >&2",
            "x".repeat(256 * 1024)
        );
        let directory = tempfile::tempdir().unwrap();
        let result = run_with_input(
            &Command::Shell { script },
            Some(Duration::from_secs(10)),
            Some(directory.path()),
            Some(b"input stays separate\n"),
        )
        .await;
        assert!(result.ok, "{}", result.stderr);
        assert_eq!(result.stdout, "input stays separate");
        let path = std::path::Path::new(&result.stderr);
        assert!(path.is_absolute());
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn streams_exit_utf8_timeout_and_size_are_checked() {
        let shell = |script: &str| Command::Shell {
            script: script.into(),
        };
        assert_eq!(
            run(&shell("printf '42'; printf diagnostic >&2"), None, false)
                .await
                .stdout,
            "42"
        );
        assert!(!run(&shell("exit 7"), None, false).await.ok);
        assert!(
            run(&shell("printf '\\377'"), None, false)
                .await
                .stderr
                .contains("UTF-8")
        );
        assert!(
            run_with_timeout(&shell("sleep 30"), Some(Duration::from_millis(20)), None)
                .await
                .stderr
                .contains("exceeded")
        );
        assert!(
            run(&shell("yes x"), None, false)
                .await
                .stderr
                .contains("64 KiB")
        );
        let response = run(
            &Command::Process {
                program: "printf".into(),
                arguments: vec!["%s".into(), "$(exit 9)".into()],
            },
            None,
            false,
        )
        .await;
        assert!(response.ok);
        assert_eq!(response.stdout, "$(exit 9)");
    }

    #[tokio::test]
    async fn the_hosts_hook_reaches_every_child_and_the_runners_own_settings_win() {
        fn mark(command: &mut std::process::Command) {
            command
                .env("LINCE_RUNNER_CHILD_ENV_TEST", "set")
                .env("LINCE_COMMAND_UNLIMITED", "hook");
        }
        assert!(set_child_env(mark));
        assert!(!set_child_env(mark), "the first hook stays");
        let read = |name: &str| format!("printf %s \"${{{name}-unset}}\"");
        let shell = Command::Shell {
            script: read("LINCE_RUNNER_CHILD_ENV_TEST"),
        };
        assert_eq!(run(&shell, None, false).await.stdout, "set");
        let process = Command::Process {
            program: "sh".into(),
            arguments: vec!["-c".into(), read("LINCE_RUNNER_CHILD_ENV_TEST")],
        };
        assert_eq!(run(&process, None, false).await.stdout, "set");
        let unlimited = Command::Shell {
            script: read("LINCE_COMMAND_UNLIMITED"),
        };
        assert_eq!(run(&unlimited, None, false).await.stdout, "unset");
        assert_eq!(run(&unlimited, None, true).await.stdout, "1");
    }

    #[tokio::test]
    async fn configured_directory_is_local_to_the_child() {
        let previous = std::env::current_dir().unwrap();
        let directory = std::env::temp_dir().join(nucleus::new_uid("command-test"));
        std::fs::create_dir(&directory).unwrap();
        let response = run(
            &Command::Process {
                program: "pwd".into(),
                arguments: Vec::new(),
            },
            Some(&directory),
            false,
        )
        .await;
        assert!(response.ok);
        assert_eq!(
            response.stdout.trim(),
            directory.canonicalize().unwrap().to_str().unwrap()
        );
        assert_eq!(std::env::current_dir().unwrap(), previous);
        std::fs::remove_dir(directory).unwrap();
    }

    #[tokio::test]
    async fn unlimited_output_is_drained_after_the_receipt_limit() {
        let response = run(
            &Command::Shell {
                script: "yes x | head -c 70000; printf finished >&2".into(),
            },
            None,
            true,
        )
        .await;
        assert!(response.ok);
        assert_eq!(response.stderr, "finished");
        assert_eq!(response.stdout.len(), 65_536);
        assert!(response.stdout.ends_with("[Output truncated]\n"));
    }
}
