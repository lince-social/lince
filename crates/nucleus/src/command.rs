use serde::{Deserialize, Serialize};

pub const MAX_SHELL_SCRIPT_BYTES: usize = 200 * 1024 * 1024;
const MAX_ARGUMENT_BYTES: usize = 16 * 1024;
const MAX_PROCESS_VALUE_BYTES: usize = 4 * 1024;
const MAX_ARGUMENTS: usize = 128;

#[expect(
    missing_docs,
    clippy::exhaustive_enums,
    reason = "Rustdoc feeds the published schema and callers match every variant"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Command {
    Shell {
        script: String,
    },
    Process {
        program: String,
        arguments: Vec<String>,
    },
}

impl Command {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Shell { script } => valid_command_text(script, MAX_SHELL_SCRIPT_BYTES)
                .then_some(())
                .ok_or_else(|| "Use a nonempty shell script up to 200 MiB without NUL bytes".into()),
            Self::Process { program, arguments } => (valid_command_text(program, MAX_PROCESS_VALUE_BYTES)
                && arguments_fit(arguments))
                .then_some(())
                .ok_or_else(|| "Use an executable and up to 128 arguments, at most 4 KiB each and 16 KiB of arguments in total, without NUL bytes".into()),
        }
    }
}

fn valid_command_text(text: &str, max_bytes: usize) -> bool {
    text.len() <= max_bytes && !text.trim().is_empty() && !text.contains('\0')
}

fn arguments_fit(arguments: &[String]) -> bool {
    arguments.len() <= MAX_ARGUMENTS
        && arguments
            .iter()
            .try_fold(MAX_ARGUMENT_BYTES, |remaining, argument| {
                let bytes = argument.len();
                if bytes > MAX_PROCESS_VALUE_BYTES || argument.contains('\0') {
                    return None;
                }
                remaining.checked_sub(bytes)
            })
            .is_some()
}

#[expect(missing_docs, reason = "Rustdoc feeds the published response schema")]
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandResponse {
    pub command: String,
    pub ok: bool,
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_limit_counts_utf8_bytes_and_keeps_process_limits_separate() {
        let mut command = Command::Shell {
            script: "x".repeat(200 * 1024 * 1024),
        };
        assert!(command.validate().is_ok());
        if let Command::Shell { script } = &mut command {
            script.pop();
            script.push('é');
        }
        assert!(command.validate().is_err());
        for script in ["  ", "echo\0bad"] {
            assert!(
                Command::Shell {
                    script: script.into()
                }
                .validate()
                .is_err()
            );
        }
        let process = |arguments| Command::Process {
            program: "printf".into(),
            arguments,
        };
        assert!(process(vec!["x".repeat(4096); 4]).validate().is_ok());
        assert!(process(vec!["x".repeat(4096); 5]).validate().is_err());
        assert!(process(vec!["x".repeat(4097)]).validate().is_err());
        assert!(process(vec![String::new(); 129]).validate().is_err());
    }
}
