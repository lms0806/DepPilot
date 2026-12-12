use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Error as IoError,
    path::{Component, Path, PathBuf},
    process::Output,
};
use thiserror::Error;

use crate::process::hidden_command;
use crate::redaction::redact;
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitStatus {
    pub branch: String,
    pub entries: Vec<String>,
    #[serde(default)]
    pub has_commits: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: char,
}
impl GitStatus {
    pub fn is_clean(&self) -> bool {
        self.entries.is_empty()
    }
}
#[derive(Debug, Error)]
pub enum GitError {
    #[error("git 실행 실패: {}", redact(&.0.to_string()))]
    Io(#[from] IoError),
    #[error("Git 저장소가 아니거나 명령이 실패했습니다: {}", redact(.0))]
    Failed(String),
}
pub fn repository_root(repo: &Path) -> Result<PathBuf, GitError> {
    let output = hidden_command("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(repo)
        .output()?;
    if !output.status.success() {
        return Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    let root = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if root.is_empty() {
        return Err(GitError::Failed(
            "Git 저장소 루트를 찾을 수 없습니다".into(),
        ));
    }
    Ok(PathBuf::from(root))
}
pub fn status(repo: &Path) -> Result<GitStatus, GitError> {
    let root = repository_root(repo)?;
    let output = hidden_command("git")
        .args(["status", "--porcelain=v1", "--branch"])
        .current_dir(&root)
        .output()?;
    if !output.status.success() {
        return Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let branch = lines
        .next()
        .unwrap_or("## HEAD")
        .trim_start_matches("## ")
        .split("...")
        .next()
        .unwrap_or("HEAD")
        .to_string();
    Ok(GitStatus {
        branch,
        entries: lines.map(str::to_owned).collect(),
        has_commits: has_commits(&root)?,
    })
}

pub fn has_commits(repo: &Path) -> Result<bool, GitError> {
    let output = hidden_command("git")
        .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .current_dir(repo)
        .output()?;
    if output.status.code() == Some(1) {
        return Ok(false);
    }
    command_result(&output)?;
    Ok(true)
}

pub fn paths_have_changes(repo: &Path, paths: &[PathBuf]) -> Result<bool, GitError> {
    if paths.is_empty() {
        return Ok(false);
    }
    let root = repository_root(repo)?;
    let comparable_root = fs::canonicalize(&root)?;
    let mut relative_paths = Vec::with_capacity(paths.len());
    for path in paths {
        let relative = if path.is_absolute() {
            let comparable_path = fs::canonicalize(path).or_else(|error| {
                path.parent()
                    .map(|parent| {
                        fs::canonicalize(parent)
                            .map(|parent| parent.join(path.file_name().unwrap_or_default()))
                    })
                    .unwrap_or(Err(error))
            })?;
            comparable_path
                .strip_prefix(&comparable_root)
                .map_err(|_| {
                    GitError::Failed(format!(
                        "Git 저장소 밖의 파일은 확인할 수 없습니다: {}",
                        path.display()
                    ))
                })?
                .to_owned()
        } else {
            path.to_owned()
        };
        relative_paths.push(
            validate_relative_path(
                relative
                    .to_str()
                    .ok_or_else(|| GitError::Failed("UTF-8이 아닌 파일 경로입니다".into()))?,
            )?
            .to_owned(),
        );
    }
    let output = hidden_command("git")
        .args(["status", "--porcelain=v1", "--untracked-files=all", "--"])
        .args(&relative_paths)
        .current_dir(root)
        .output()?;
    if !output.status.success() {
        return Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    Ok(!output.stdout.is_empty())
}

pub fn diff(repo: &Path, staged: bool) -> Result<String, GitError> {
    let root = repository_root(repo)?;
    let mut command = hidden_command("git");
    command.args(["diff", "--no-ext-diff", "--no-color"]);
    if staged {
        command.arg("--cached");
    }
    let output = command.current_dir(root).output()?;
    if !output.status.success() {
        return Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn changed_files(repo: &Path, staged: bool) -> Result<Vec<ChangedFile>, GitError> {
    let (unstaged_files, staged_files) = working_changes(repo)?;
    Ok(if staged { staged_files } else { unstaged_files })
}

/// Both lists come from the same status response, including every untracked file.
pub fn working_changes(repo: &Path) -> Result<(Vec<ChangedFile>, Vec<ChangedFile>), GitError> {
    let root = repository_root(repo)?;
    let output = hidden_command("git")
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .current_dir(root)
        .output()?;
    command_result(&output)?;
    Ok((
        parse_changed_files(&output.stdout, false)?,
        parse_changed_files(&output.stdout, true)?,
    ))
}

/// Porcelain -z returns literal UTF-8 paths, with a second NUL field for rename sources.
pub fn parse_changed_files(bytes: &[u8], staged: bool) -> Result<Vec<ChangedFile>, GitError> {
    let invalid = || GitError::Failed("Invalid Git porcelain status response".into());
    let mut entries = bytes.split(|byte| *byte == 0).peekable();
    let mut files = Vec::new();
    while let Some(entry) = entries.next() {
        if entry.is_empty() && entries.peek().is_none() {
            break;
        }
        let index = entry.first().copied().ok_or_else(invalid)?;
        let worktree = entry.get(1).copied().ok_or_else(invalid)?;
        if entry.get(2) != Some(&b' ') {
            return Err(invalid());
        }
        let path = String::from_utf8(entry.get(3..).ok_or_else(invalid)?.to_vec())
            .map_err(|_| GitError::Failed("Git filename is not valid UTF-8".into()))?;
        if path.is_empty() {
            return Err(invalid());
        }
        if matches!(index, b'R' | b'C') || matches!(worktree, b'R' | b'C') {
            entries
                .next()
                .filter(|source| !source.is_empty())
                .ok_or_else(invalid)?;
        }
        let include = if staged {
            index != b' ' && index != b'?' && index != b'!'
        } else {
            worktree != b' ' && worktree != b'!'
        };
        if include {
            files.push(ChangedFile {
                path,
                status: char::from(if staged { index } else { worktree }),
            });
        }
    }
    Ok(files)
}
pub fn diff_file(repo: &Path, path: &str, staged: bool) -> Result<String, GitError> {
    let root = repository_root(repo)?;
    let relative = validate_relative_path(path)?;
    let mut command = hidden_command("git");
    command.args(["--literal-pathspecs", "diff", "--no-ext-diff", "--no-color"]);
    if staged {
        command.arg("--cached");
    }
    let output = command
        .arg("--")
        .arg(relative)
        .current_dir(&root)
        .output()?;
    if !output.status.success() {
        return Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    let diff = String::from_utf8_lossy(&output.stdout).into_owned();
    if !diff.is_empty() || staged {
        return Ok(diff);
    }
    let full_path = root.join(relative);
    let metadata = fs::metadata(&full_path)?;
    if metadata.len() > 1_048_576 {
        return Ok("새 파일이 1 MiB보다 커서 내용을 표시하지 않습니다.".into());
    }
    match fs::read_to_string(full_path) {
        Ok(contents) => {
            let mut synthetic = format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
                contents.lines().count()
            );
            for line in contents.lines() {
                synthetic.push('+');
                synthetic.push_str(line);
                synthetic.push('\n');
            }
            Ok(synthetic)
        }
        Err(_) => Ok("바이너리 파일은 내용을 표시하지 않습니다.".into()),
    }
}

pub fn stage_file(repo: &Path, path: &str) -> Result<(), GitError> {
    let root = repository_root(repo)?;
    let relative = validate_relative_path(path)?;
    let output = hidden_command("git")
        .args(["--literal-pathspecs", "add", "--"])
        .arg(relative)
        .current_dir(root)
        .output()?;
    command_result(&output)
}

pub fn stage_all(repo: &Path) -> Result<(), GitError> {
    let root = repository_root(repo)?;
    let output = hidden_command("git")
        .args(["add", "--all", "--", "."])
        .current_dir(root)
        .output()?;
    command_result(&output)
}

/// Reset only index entries, preserving HEAD and all working-tree files.
pub fn unstage_all(repo: &Path) -> Result<(), GitError> {
    let root = repository_root(repo)?;
    let output = hidden_command("git")
        .args(["reset", "--", "."])
        .current_dir(root)
        .output()?;
    command_result(&output)
}

/// Discard only worktree edits; the index (including partially staged content) is preserved.
pub fn discard_file(repo: &Path, path: &str) -> Result<(), GitError> {
    let relative = validate_relative_path(path)?;
    let root = repository_root(repo)?;
    let file = changed_files(&root, false)?
        .into_iter()
        .find(|file| file.path == path)
        .ok_or_else(|| {
            GitError::Failed(
                "This file no longer has unstaged changes. Refresh and try again.".into(),
            )
        })?;
    if fs::symlink_metadata(root.join(relative)).is_ok_and(|meta| meta.is_dir()) {
        return Err(GitError::Failed(
            "Discarding directories or submodules is not supported.".into(),
        ));
    }
    if file.status == '?' {
        let full = root.join(relative);
        let parent = full
            .parent()
            .ok_or_else(|| GitError::Failed("Invalid file parent".into()))?;
        if !fs::canonicalize(parent)?.starts_with(fs::canonicalize(&root)?) {
            return Err(GitError::Failed("File is outside the repository".into()));
        }
        // remove_file cannot recurse if the target becomes a directory after the check.
        fs::remove_file(full)?;
        return Ok(());
    }
    let output = hidden_command("git")
        .args(discard_arguments(path))
        .current_dir(root)
        .output()?;
    command_result(&output)
}

pub fn discard_arguments(path: &str) -> Vec<String> {
    let args = vec!["--literal-pathspecs", "restore", "--worktree", "--", path];
    args.into_iter().map(str::to_owned).collect()
}

pub fn unstage_file(repo: &Path, path: &str) -> Result<(), GitError> {
    let root = repository_root(repo)?;
    let relative = validate_relative_path(path)?;
    let restore = hidden_command("git")
        .args(["--literal-pathspecs", "restore", "--staged", "--"])
        .arg(relative)
        .current_dir(&root)
        .output()?;
    if restore.status.success() {
        return Ok(());
    }
    let reset = hidden_command("git")
        .args(["--literal-pathspecs", "reset", "--"])
        .arg(relative)
        .current_dir(root)
        .output()?;
    command_result(&reset)
}

pub fn commit(repo: &Path, message: &str) -> Result<String, GitError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(GitError::Failed("커밋 메시지가 비어 있습니다".into()));
    }
    if changed_files(repo, true)?.is_empty() {
        return Err(GitError::Failed("Staged 파일이 없습니다".into()));
    }
    let root = repository_root(repo)?;
    let output = hidden_command("git")
        .args(["commit", "-m"])
        .arg(message)
        .current_dir(root)
        .output()?;
    if !output.status.success() {
        return Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    Ok(redact(String::from_utf8_lossy(&output.stdout).trim()))
}

pub fn push(repo: &Path) -> Result<String, GitError> {
    let root = repository_root(repo)?;
    let output = hidden_command("git")
        .current_dir(&root)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
        .output()?;
    command_result(&output)?;
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let config = |key: &str| -> Result<Option<String>, GitError> {
        let output = hidden_command("git")
            .current_dir(&root)
            .args(["config", "--get", key])
            .output()?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        command_result(&output)?;
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    };
    let remote = config(&format!("branch.{branch}.remote"))?;
    let merge = config(&format!("branch.{branch}.merge"))?;
    let upstream = remote.is_some() && merge.is_some();
    let remote = match remote {
        Some(remote) => remote,
        None => {
            let output = hidden_command("git")
                .current_dir(&root)
                .arg("remote")
                .output()?;
            command_result(&output)?;
            let text = String::from_utf8_lossy(&output.stdout);
            let remotes = text.lines().collect::<Vec<_>>();
            if remotes.contains(&"origin") {
                "origin".to_owned()
            } else if let [remote] = remotes.as_slice() {
                (*remote).to_owned()
            } else {
                return Err(GitError::Failed(
                    "Configure an upstream branch or a single remote before pushing.".into(),
                ));
            }
        }
    };
    if remote == "." {
        return Err(GitError::Failed(
            "The upstream points to the local repository, not a remote.".into(),
        ));
    }
    let destination = merge.unwrap_or_else(|| format!("refs/heads/{branch}"));
    if !destination.starts_with("refs/heads/") {
        return Err(GitError::Failed(
            "Push destination must be a branch.".into(),
        ));
    }
    let mut command = hidden_command("git");
    command
        .current_dir(&root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "Never")
        .arg("push");
    if !upstream {
        command.arg("--set-upstream");
    }
    let output = command
        .arg("--")
        .arg(&remote)
        .arg(format!("HEAD:{destination}"))
        .output()?;
    command_result(&output)?;
    Ok(redact(&format!(
        "Push complete: {branch} → {remote}/{destination}\n{}",
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn validate_relative_path(path: &str) -> Result<&Path, GitError> {
    let relative = Path::new(path);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(GitError::Failed("유효하지 않은 파일 경로입니다".into()));
    }
    Ok(relative)
}

fn command_result(output: &Output) -> Result<(), GitError> {
    if output.status.success() {
        Ok(())
    } else {
        Err(GitError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ))
    }
}
