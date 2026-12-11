use crate::{remote, sftp::Sftp, ssh};
use deppilot_core::git::{self, ChangedFile, GitStatus};
use deppilot_storage::config::{RegisteredProject, SshProject};

pub struct ProjectGit<'a> {
    project: &'a RegisteredProject,
}
impl<'a> ProjectGit<'a> {
    pub fn new(project: &'a RegisteredProject) -> Self {
        Self { project }
    }
    fn source(&self) -> Result<&SshProject, String> {
        self.project.ssh.as_ref().ok_or("Missing SSH source".into())
    }
    fn root(&self) -> Result<String, String> {
        let source = self.source()?;
        remote::text(
            source,
            &source.path,
            &remote::args(&["git", "rev-parse", "--show-toplevel"]),
        )
    }
    fn execute(&self, args: &[String]) -> Result<String, String> {
        remote::text(self.source()?, &self.root()?, args)
    }
    pub fn status(&self) -> Result<GitStatus, String> {
        if self.project.ssh.is_none() {
            return git::status(&self.project.path).map_err(|e| e.to_string());
        }
        let text = self.execute(&remote::args(&[
            "git",
            "status",
            "--porcelain=v1",
            "--branch",
        ]))?;
        let mut lines = text.lines();
        let branch = lines
            .next()
            .unwrap_or("## HEAD")
            .trim_start_matches("## ")
            .split("...")
            .next()
            .unwrap_or("HEAD")
            .to_owned();
        Ok(GitStatus {
            branch,
            entries: lines.map(str::to_owned).collect(),
        })
    }
    pub fn changed_files(&self, staged: bool) -> Result<Vec<ChangedFile>, String> {
        if self.project.ssh.is_none() {
            return git::changed_files(&self.project.path, staged).map_err(|e| e.to_string());
        }
        let out = remote::output(
            self.source()?,
            &self.root()?,
            &remote::args(&[
                "git",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
            ]),
        )?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        parse_files(&out.stdout, staged)
    }
    pub fn diff_file(&self, path: &str, staged: bool) -> Result<String, String> {
        if self.project.ssh.is_none() {
            return git::diff_file(&self.project.path, path, staged).map_err(|e| e.to_string());
        }
        validate_path(path)?;
        let mut args = remote::args(&[
            "git",
            "--literal-pathspecs",
            "diff",
            "--no-ext-diff",
            "--no-color",
        ]);
        if staged {
            args.push("--cached".into());
        }
        args.extend(["--".into(), path.into()]);
        let diff = self.execute(&args)?;
        if !diff.is_empty() || staged {
            return Ok(diff);
        }
        let root = self.root()?;
        let mut client = Sftp::connect(self.source()?)?;
        let full = ssh::join(&root, path);
        let actual = client.realpath(&full)?;
        if !actual.starts_with(&format!("{}/", root.trim_end_matches('/'))) {
            return Err("File is outside the remote repository".into());
        }
        let bytes = client.read(&full, 1_048_576)?;
        Ok(String::from_utf8(bytes)
            .map(|s| {
                s.lines()
                    .map(|line| format!("+{line}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_else(|_| "Binary file".into()))
    }
    pub fn stage_file(&self, path: &str) -> Result<(), String> {
        if self.project.ssh.is_none() {
            return git::stage_file(&self.project.path, path).map_err(|e| e.to_string());
        }
        validate_path(path)?;
        self.execute(&remote::args(&[
            "git",
            "--literal-pathspecs",
            "add",
            "--",
            path,
        ]))?;
        Ok(())
    }
    pub fn unstage_file(&self, path: &str) -> Result<(), String> {
        if self.project.ssh.is_none() {
            return git::unstage_file(&self.project.path, path).map_err(|e| e.to_string());
        }
        validate_path(path)?;
        if self
            .execute(&remote::args(&["git", "rev-parse", "--verify", "HEAD"]))
            .is_ok()
        {
            self.execute(&remote::args(&[
                "git",
                "--literal-pathspecs",
                "reset",
                "--quiet",
                "HEAD",
                "--",
                path,
            ]))?;
        } else {
            self.execute(&remote::args(&[
                "git",
                "--literal-pathspecs",
                "rm",
                "--cached",
                "--",
                path,
            ]))?;
        }
        Ok(())
    }
    pub fn commit(&self, message: &str) -> Result<String, String> {
        if self.project.ssh.is_none() {
            return git::commit(&self.project.path, message).map_err(|e| e.to_string());
        }
        if message.trim().is_empty() {
            return Err("Enter a commit message".into());
        }
        if self.changed_files(true)?.is_empty() {
            return Err("No staged files".into());
        }
        self.execute(&remote::args(&["git", "commit", "-m", message.trim()]))
    }
    pub fn push(&self) -> Result<String, String> {
        if self.project.ssh.is_none() {
            return git::push(&self.project.path).map_err(|e| e.to_string());
        }
        let branch = self.execute(&remote::args(&[
            "git",
            "symbolic-ref",
            "--quiet",
            "--short",
            "HEAD",
        ]))?;
        let config = |key: &str| -> Result<Option<String>, String> {
            let out = remote::output(
                self.source()?,
                &self.root()?,
                &remote::args(&["git", "config", "--get", key]),
            )?;
            if out.status.code() == Some(1) {
                return Ok(None);
            }
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()))
        };
        let configured = config(&format!("branch.{branch}.remote"))?;
        let merge = config(&format!("branch.{branch}.merge"))?;
        let upstream = configured.is_some() && merge.is_some();
        let remote = if let Some(remote) = configured {
            remote
        } else {
            let text = self.execute(&remote::args(&["git", "remote"]))?;
            let remotes = text.lines().collect::<Vec<_>>();
            if remotes.contains(&"origin") {
                "origin".into()
            } else if let [remote] = remotes.as_slice() {
                (*remote).into()
            } else {
                return Err("Configure an upstream or a single remote before pushing".into());
            }
        };
        if remote == "." {
            return Err("Upstream points to the local repository".into());
        }
        let destination = merge.unwrap_or_else(|| format!("refs/heads/{branch}"));
        if !destination.starts_with("refs/heads/") {
            return Err("Push destination must be a branch".into());
        }
        let mut args = remote::args(&["git", "push"]);
        if !upstream {
            args.push("--set-upstream".into());
        }
        args.extend(["--".into(), remote.clone(), format!("HEAD:{destination}")]);
        let out = remote::output(self.source()?, &self.root()?, &args)?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        Ok(format!(
            "Push complete: {branch} → {remote}/{destination}\n{}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}
pub fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\0')
        || path.split('/').any(|p| p == ".." || p.is_empty())
    {
        return Err("Invalid repository-relative path".into());
    }
    Ok(())
}
pub fn parse_files(bytes: &[u8], staged: bool) -> Result<Vec<ChangedFile>, String> {
    let mut entries = bytes.split(|b| *b == 0).filter(|e| !e.is_empty());
    let mut files = Vec::new();
    while let Some(entry) = entries.next() {
        let index = entry.first().copied().ok_or("Missing index status")?;
        let worktree = entry.get(1).copied().ok_or("Missing worktree status")?;
        if entry.get(2) != Some(&b' ') {
            return Err("Invalid Git porcelain status separator".into());
        }
        let path = String::from_utf8(entry.get(3..).ok_or("Missing changed path")?.to_vec())
            .map_err(|e| e.to_string())?;
        if index == b'R' || index == b'C' || worktree == b'R' || worktree == b'C' {
            entries.next().ok_or("Missing rename source")?;
        }
        let include = if staged {
            index != b' ' && index != b'?'
        } else {
            worktree != b' '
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
