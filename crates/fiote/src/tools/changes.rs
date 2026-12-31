use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::{ErrorKind, Read},
    process::Stdio,
    time::Duration,
};

use cap_std::fs::Dir;
use similar::TextDiff;
use tokio::{io::AsyncReadExt, time::timeout};

use super::RunCommand;

const DIFF_BYTES: usize = 12 * 1024;
const FILE_BYTES: usize = 128 * 1024;
const FILES: usize = 1024;
const SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
const SNAPSHOT_TIME: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Patch(String);

impl fmt::Write for Patch {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let remaining = DIFF_BYTES.saturating_sub(self.0.len());
        if text.len() > remaining {
            self.0
                .push_str(&text[..text.floor_char_boundary(remaining)]);
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

#[must_use]
pub fn file_diff(path: &str, before: Option<&str>, after: Option<&str>) -> Option<String> {
    if before == after {
        return None;
    }
    let old = before.map_or_else(|| "/dev/null".into(), |_| format!("a/{path}"));
    let new = after.map_or_else(|| "/dev/null".into(), |_| format!("b/{path}"));
    let mut patch = Patch::default();
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(50))
        .diff_lines(before.unwrap_or_default(), after.unwrap_or_default());
    let result = fmt::write(
        &mut patch,
        format_args!("{}", diff.unified_diff().header(&old, &new)),
    );
    if result.is_err() {
        patch.0.push_str("\n[Diff truncated]\n");
    } else if patch.0.is_empty() {
        patch.0 = format!("--- {old}\n+++ {new}\n");
    }
    Some(patch.0)
}

pub(super) struct GitSnapshot {
    head: String,
    dirty: BTreeMap<String, FileState>,
}

#[derive(PartialEq)]
enum FileState {
    Missing,
    Text(String),
    Unsupported,
}

impl FileState {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

impl GitSnapshot {
    pub(super) async fn capture(directory: &RunCommand) -> Option<Self> {
        directory.root.symlink_metadata(".git").ok()?;
        timeout(SNAPSHOT_TIME, async {
            let head =
                String::from_utf8(git(directory, &["rev-parse", "--verify", "HEAD"], 100).await??)
                    .ok()?;
            let head = head.trim().to_owned();
            if head.len() < 40 || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            let paths = dirty_paths(directory, &head).await?;
            let dir = &directory.root;
            let mut retained = 0;
            let dirty = paths
                .into_iter()
                .map(|path| {
                    let mut state = read_file(dir, &path);
                    if let FileState::Text(text) = &state {
                        if retained + text.len() > SNAPSHOT_BYTES {
                            state = FileState::Unsupported;
                        } else {
                            retained += text.len();
                        }
                    }
                    (path, state)
                })
                .collect();
            Some(Self { head, dirty })
        })
        .await
        .ok()
        .flatten()
    }

    pub(super) async fn changes(self, directory: &RunCommand) -> Option<String> {
        timeout(SNAPSHOT_TIME, async {
            let mut paths = dirty_paths(directory, &self.head).await?;
            paths.extend(self.dirty.keys().cloned());
            let dir = &directory.root;
            let mut patch = Patch::default();
            for path in paths {
                let before = if let Some(state) = self.dirty.get(&path) {
                    state
                } else {
                    let revision = format!("{}:./{path}", self.head);
                    let state = match git(directory, &["show", &revision], FILE_BYTES).await {
                        Some(Some(bytes)) => text_state(bytes),
                        Some(None) => FileState::Missing,
                        None => FileState::Unsupported,
                    };
                    if append_change(&mut patch, &path, &state, &read_file(dir, &path)).is_err() {
                        break;
                    }
                    continue;
                };
                if append_change(&mut patch, &path, before, &read_file(dir, &path)).is_err() {
                    break;
                }
            }
            (!patch.0.is_empty()).then(|| {
                format!(
                    "Working tree changes observed during this command\n\n{}",
                    patch.0
                )
            })
        })
        .await
        .ok()
        .flatten()
    }
}

fn append_change(
    patch: &mut Patch,
    path: &str,
    before: &FileState,
    after: &FileState,
) -> fmt::Result {
    use fmt::Write as _;
    if before == after {
        return Ok(());
    }
    let result = if *before == FileState::Unsupported || *after == FileState::Unsupported {
        writeln!(patch, "{path}: text diff unavailable")
    } else if let Some(change) = file_diff(path, before.text(), after.text()) {
        patch.write_str(&change)
    } else {
        Ok(())
    };
    if result.is_err() {
        patch.0.push_str("\n[Diff truncated]\n");
    }
    result
}

async fn dirty_paths(directory: &RunCommand, head: &str) -> Option<BTreeSet<String>> {
    let tracked = git(
        directory,
        &[
            "diff",
            "--name-only",
            "--no-ext-diff",
            "--no-textconv",
            "--relative",
            "--no-renames",
            "-z",
            head,
            "--",
            ".",
        ],
        256 * 1024,
    )
    .await??;
    let untracked = git(
        directory,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
        256 * 1024,
    )
    .await??;
    let paths: BTreeSet<_> = tracked
        .split(|&b| b == 0)
        .chain(untracked.split(|&b| b == 0))
        .filter(|path| !path.is_empty())
        .filter_map(|path| std::str::from_utf8(path).ok().map(str::to_owned))
        .collect();
    (paths.len() <= FILES).then_some(paths)
}

fn read_file(directory: &Dir, path: &str) -> FileState {
    match directory.symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= FILE_BYTES as u64 => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return FileState::Missing,
        _ => return FileState::Unsupported,
    }
    let mut bytes = Vec::new();
    match directory
        .open(path)
        .and_then(|file| file.take((FILE_BYTES + 1) as u64).read_to_end(&mut bytes))
    {
        Ok(_) if bytes.len() <= FILE_BYTES => text_state(bytes),
        _ => FileState::Unsupported,
    }
}

fn text_state(bytes: Vec<u8>) -> FileState {
    if bytes.contains(&0) {
        return FileState::Unsupported;
    }
    String::from_utf8(bytes).map_or(FileState::Unsupported, FileState::Text)
}

async fn git(directory: &RunCommand, args: &[&str], limit: usize) -> Option<Option<Vec<u8>>> {
    let mut child = directory
        .command("git", args)
        .ok()?
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    if bytes.len() > limit {
        return None;
    }
    Some(child.wait().await.ok()?.success().then_some(bytes))
}

pub fn branch(directory: &std::path::Path) -> Option<String> {
    let root = Dir::open_ambient_dir(directory, cap_std::ambient_authority()).ok()?;
    if !root.symlink_metadata(".git/HEAD").ok()?.is_file() {
        return None;
    }
    let mut head = String::new();
    root.open(".git/HEAD")
        .ok()?
        .take(1025)
        .read_to_string(&mut head)
        .ok()?;
    let head = head.trim();
    if let Some(name) = head.strip_prefix("ref: refs/heads/") {
        return (name.len() <= 1000 && !name.is_empty() && !name.chars().any(char::is_control))
            .then(|| name.to_owned());
    }
    (matches!(head.len(), 40 | 64) && head.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("Detached · {}", &head[..8]))
}

impl RunCommand {
    pub async fn branches(&self, switch: Option<&str>) -> Result<Vec<String>, String> {
        let result = timeout(
            SNAPSHOT_TIME,
            git(
                self,
                &[
                    "for-each-ref",
                    "--count=256",
                    "--sort=-committerdate",
                    "--format=%(refname:strip=2)",
                    "refs/heads/",
                ],
                65536,
            ),
        )
        .await
        .ok()
        .flatten()
        .flatten()
        .ok_or("Cannot list local branches inside the project sandbox.")?;
        let names: Vec<_> = String::from_utf8_lossy(&result)
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control))
            .map(str::to_owned)
            .collect();
        if let Some(name) = switch {
            if !names.iter().any(|s| s == name) {
                return Err("Choose an existing local branch.".into());
            }
            let clean = timeout(
                SNAPSHOT_TIME,
                git(
                    self,
                    &[
                        "-c",
                        "core.fsmonitor=false",
                        "status",
                        "--porcelain",
                        "--untracked-files=normal",
                    ],
                    4096,
                ),
            )
            .await
            .ok()
            .flatten()
            .flatten()
            .is_some_and(|s| s.is_empty());
            if !clean {
                return Err("Commit or stash local changes before switching branches.".into());
            }
            let mut command = self.command(
                "git",
                &[
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "core.fsmonitor=false",
                    "switch",
                    "--no-guess",
                    "--no-overwrite-ignore",
                    "--no-recurse-submodules",
                    "--",
                    name,
                ],
            )?;
            let status = command
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err("Git could not switch branches. Check the working folder.".into());
            }
        }
        Ok(names)
    }
}

#[cfg(test)]
mod branch_tests {
    use super::*;

    #[test]
    fn only_reports_a_branch_or_a_detached_revision_in_the_granted_folder() {
        let dir = tempfile::tempdir().unwrap();
        let git = dir.path().join(".git");
        std::fs::create_dir(&git).unwrap();
        let head = git.join("HEAD");
        std::fs::write(&head, "ref: refs/heads/dev/ui\n").unwrap();
        assert_eq!(branch(dir.path()).as_deref(), Some("dev/ui"));
        std::fs::write(&head, "1234567890".repeat(4)).unwrap();
        assert_eq!(branch(dir.path()).as_deref(), Some("Detached · 12345678"));
        std::fs::write(&head, "ref: refs/heads/first\nsecond").unwrap();
        assert_eq!(branch(dir.path()), None);
    }
}
