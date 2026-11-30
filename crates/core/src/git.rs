use serde::{Deserialize, Serialize};
use std::{path::Path, process::Command};
use thiserror::Error;
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitStatus {
    pub branch: String,
    pub entries: Vec<String>,
}
impl GitStatus {
    pub fn is_clean(&self) -> bool {
        self.entries.is_empty()
    }
}
#[derive(Debug, Error)]
pub enum GitError {
    #[error("git 실행 실패: {0}")]
    Io(#[from] std::io::Error),
    #[error("Git 저장소가 아니거나 명령이 실패했습니다: {0}")]
    Failed(String),
}
pub fn status(repo: &Path) -> Result<GitStatus, GitError> {
    let output = Command::new("git")
        .args(["status", "--porcelain=v1", "--branch"])
        .current_dir(repo)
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
    })
}
