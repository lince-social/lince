use std::{io::Read, path::Path};

use super::*;

pub(super) const ISOLATED_AGENT: &str = "Folder isolation blocks network, host credentials and external login terminals. Use a native provider, or explicitly confirm unrestricted execution to grant this agent host access.";

pub(super) fn requires_node(config: &Config) -> bool {
    fn node_program(value: &str) -> bool {
        let value = value
            .trim_matches(['\'', '"', ';'])
            .trim_start_matches("#!");
        let path = Path::new(value);
        matches!(
            path.file_stem().and_then(|name| name.to_str()),
            Some("node" | "nodejs" | "npm" | "npx")
        ) || matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("js" | "cjs" | "mjs")
        )
    }
    if node_program(&config.command.to_string_lossy()) {
        return true;
    }
    let command = resolve(config).unwrap_or_else(|_| config.command.clone());
    if node_program(&command.to_string_lossy()) {
        return true;
    }
    if matches!(
        config.command.file_name().and_then(|name| name.to_str()),
        Some("env" | "sh" | "bash")
    ) && config
        .args
        .iter()
        .flat_map(|arg| arg.split_whitespace())
        .any(node_program)
    {
        return true;
    }
    let Ok(file) = std::fs::File::open(command) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file.take(8192).read_to_end(&mut bytes).is_err() || !bytes.starts_with(b"#!") {
        return false;
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .enumerate()
        .filter(|(index, line)| *index == 0 || !line.trim_start().starts_with('#'))
        .flat_map(|(_, line)| line.split_whitespace())
        .any(node_program)
}

pub(super) fn environment(config: &Config) -> BTreeMap<String, String> {
    let mut environment = config.environment.clone();
    if cfg!(target_os = "linux") {
        environment.entry("LD_LIBRARY_PATH".into()).or_default();
    }
    environment
}

pub(super) fn agent_config(config: &Config) -> Result<AcpAgentConfig, String> {
    let command = resolve(config)?;
    if let Some(scope) = config.scope.filter(|_| config.isolated()) {
        if config
            .additional_directories
            .iter()
            .any(|path| !path.starts_with(&config.directory))
        {
            return Err(format!(
                "Extra directories must be inside the working folder. {ISOLATED_AGENT}"
            ));
        }
        let command = command.canonicalize().map_err(|e| e.to_string())?;
        let sandbox =
            crate::tools::sandbox::Sandbox::new(&config.directory, scope, Some(&command))?;
        let mut args = sandbox
            .arguments
            .into_iter()
            .map(|arg| {
                arg.into_string()
                    .map_err(|_| "Invalid isolated agent path encoding.")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let agent = if config.environment.is_empty() {
            AcpAgentConfig::new(sandbox.launcher)
        } else {
            let mut shell = String::from(
                r#"exec 4<&0
printf '%s\0'"#,
            );
            let mut env = BTreeMap::new();
            for (index, (key, value)) in config.environment.iter().enumerate() {
                if key.is_empty()
                    || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || matches!(
                        key.as_str(),
                        "HOME"
                            | "TMPDIR"
                            | "PATH"
                            | "IFS"
                            | "ENV"
                            | "SHELLOPTS"
                            | "BASHOPTS"
                            | "CDPATH"
                            | "GCONV_PATH"
                            | "GLIBC_TUNABLES"
                    )
                    || ["LD_", "BASH_", "GIT_", "XDG_"]
                        .iter()
                        .any(|p| key.starts_with(p))
                {
                    return Err(format!(
                        "Reserved or invalid agent environment variable. {ISOLATED_AGENT}"
                    ));
                }
                let name = format!("FIOTE_AGENT_VALUE_{index}");
                shell.push_str(&format!(r#" --setenv '{key}' "${name}""#));
                env.insert(name, value.clone());
            }
            shell.push_str(r#" | (exec 3<&0; exec 0<&4; exec 4<&-; exec "$@")"#);
            let separator = args
                .iter()
                .position(|a| a == "--")
                .ok_or("Invalid isolation options.")?;
            args.splice(separator..separator, ["--args".to_owned(), "3".to_owned()]);
            AcpAgentConfig::new("/bin/sh")
                .arg("-c")
                .arg(shell)
                .arg("fiote-agent")
                .arg(
                    sandbox
                        .launcher
                        .to_str()
                        .ok_or("Invalid bubblewrap path.")?,
                )
                .envs(env)
        };
        return Ok(agent
            .args(args)
            .args(config.args.clone())
            .env("BASH_ENV", "")
            .env("ENV", "")
            .env("LD_LIBRARY_PATH", "")
            .env("LD_PRELOAD", ""));
    }
    #[cfg(unix)]
    let agent = AcpAgentConfig::new("/bin/sh").args([
        "-c",
        r#"cd -P "$1" && shift && exec "$@""#,
        "fiote-agent",
        config
            .directory
            .to_str()
            .ok_or("Invalid working folder encoding.")?,
        command.to_str().ok_or("Invalid agent path encoding.")?,
    ]);
    #[cfg(not(unix))]
    let agent = AcpAgentConfig::new(command);
    Ok(agent.args(config.args.clone()).envs(environment(config)))
}

fn executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn resolve(config: &Config) -> Result<PathBuf, String> {
    if config.command.is_absolute() || config.command.components().count() > 1 {
        let path = if config.command.is_absolute() {
            config.command.clone()
        } else {
            config.directory.join(&config.command)
        };
        return executable(&path).then_some(path).ok_or_else(|| {
            format!(
                "The agent executable '{}' is missing or cannot be run. Choose an installed executable in Agent options.",
                config.command.display()
            )
        });
    }
    let path = config
        .environment
        .get("PATH")
        .map(std::ffi::OsString::from)
        .or_else(|| std::env::var_os("PATH"));
    if let Some(path) = path
        && let Some(found) = std::env::split_paths(&path)
            .map(|directory| directory.join(&config.command))
            .find(|path| executable(path))
    {
        return found.canonicalize().map_err(|error| error.to_string());
    }
    Err(format!(
        "The agent executable '{}' was not found. Install it or choose its full path in Agent options, then check the connection again. Restart Lince after installing an agent.",
        config.command.display()
    ))
}

pub(super) fn account() -> String {
    #[cfg(unix)]
    {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status")
            && let Some(uid) = status
                .lines()
                .find_map(|line| line.strip_prefix("Uid:"))
                .and_then(|line| line.split_whitespace().nth(1))
        {
            return format!("runtime uid {uid}");
        }
        if let Ok(output) = std::process::Command::new("id").arg("-u").output()
            && output.status.success()
        {
            return format!(
                "runtime uid {}",
                String::from_utf8_lossy(&output.stdout).trim()
            );
        }
    }
    "runtime account unavailable".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(command: PathBuf, directory: &Path) -> Config {
        serde_json::from_value(serde_json::json!({
            "command":command,"args":[],"directory":directory
        }))
        .unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scoped_acp_preserves_stdio_and_only_explicit_variables_in_the_project() {
        use crate::config::ProjectScope;
        use std::{fs, io::Write, os::unix::fs::PermissionsExt, process::Stdio};

        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("agent project");
        fs::create_dir(&folder).unwrap();
        fs::write(root.path().join("private"), "private").unwrap();
        let executable = root.path().join("agent");
        fs::write(
            &executable,
            r#"#!/bin/sh
set -eu
test ! -e ../private
test -z "${HOST_ONLY-}"
read -r request
printf '%s\n%s\n%s' "$request" "$EXPLICIT" "$PWD"
printf success > answer
"#,
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let mut configured = config(executable, &folder);
        configured.scope = Some(ProjectScope::Folder);
        let value = "literal $(pwd) ' $HOST_ONLY";
        configured
            .environment
            .insert("EXPLICIT".into(), value.into());
        let agent = agent_config(&configured).unwrap();
        assert!(agent.arguments().iter().all(|arg| !arg.contains(value)));
        let mut child = std::process::Command::new(agent.command())
            .args(agent.arguments())
            .envs(agent.environment())
            .env("HOST_ONLY", "no")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"input\n").unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("input\n{value}\n{}", folder.display())
        );
        assert_eq!(
            fs::read_to_string(folder.join("answer")).unwrap(),
            "success"
        );
        configured
            .environment
            .insert("LD_PRELOAD".into(), "no".into());
        assert!(agent_config(&configured).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn agent_starts_in_the_chosen_folder_with_literal_arguments() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("a project with ' and $");
        std::fs::create_dir(&folder).unwrap();
        let mut configured = config("/bin/sh".into(), &folder);
        let literal = "a b ' * $HOME $(pwd)";
        configured.args = vec![
            "-c".into(),
            r#"pwd -P && printf '%s' "$1""#.into(),
            "test".into(),
            literal.into(),
        ];
        configured.validate().unwrap();
        let agent = agent_config(&configured).unwrap();
        let result = std::process::Command::new(agent.command())
            .args(agent.arguments())
            .envs(agent.environment())
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{}\n{literal}", configured.directory.display())
        );
    }

    #[test]
    fn node_launch_commands_are_rejected_before_execution() {
        let root = tempfile::tempdir().unwrap();
        for command in [
            "node",
            "nodejs",
            "npm",
            "npx",
            "agent.js",
            "agent.mjs",
            "agent.cjs",
        ] {
            let mut configured = config(command.into(), root.path());
            let error = configured.validate().unwrap_err();
            assert!(error.contains("Node.js"), "{command}: {error}");
        }
        let mut configured = config("sh".into(), root.path());
        configured.args = vec!["-c".into(), "exec node /missing/agent.js".into()];
        assert!(configured.validate().unwrap_err().contains("Node.js"));
    }

    #[cfg(unix)]
    #[test]
    fn node_wrappers_and_path_aliases_are_inspected_without_running_them() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let wrapper = root.path().join("codex-acp");
        let marker = root.path().join("must-not-run");
        for body in [
            "#!/usr/bin/env node\nrequire('missing');\n".into(),
            format!(
                "#!/bin/sh\ntouch {}\nexec node /missing/agent.js\n",
                marker.display()
            ),
        ] {
            std::fs::write(&wrapper, body).unwrap();
            std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut configured = config("codex-acp".into(), root.path());
            configured
                .environment
                .insert("PATH".into(), root.path().to_string_lossy().into());
            assert!(configured.validate().unwrap_err().contains("Node.js"));
            assert!(!marker.exists());
        }
        std::fs::write(&wrapper, "#!/bin/sh\nexit 0\n").unwrap();
        config(wrapper, root.path()).validate().unwrap();
    }
}
