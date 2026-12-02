use crate::Ecosystem;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use walkdir::{DirEntry, WalkDir};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetectedProject {
    pub path: PathBuf,
    pub ecosystems: Vec<Ecosystem>,
    pub has_git: bool,
}
#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub max_depth: usize,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self { max_depth: 8 }
    }
}
pub struct ProjectScanner {
    options: ScanOptions,
}
impl ProjectScanner {
    pub fn new(options: ScanOptions) -> Self {
        Self { options }
    }
    pub fn scan(&self, root: &Path) -> Vec<DetectedProject> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        for entry in WalkDir::new(root)
            .max_depth(self.options.max_depth)
            .into_iter()
            .filter_entry(allowed)
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
        {
            let Some(parent) = entry.path().parent() else {
                continue;
            };
            let ecosystem = match entry.file_name().to_str() {
                Some("package.json") => Ecosystem::Npm,
                Some("Cargo.toml") if parent.join("Cargo.lock").is_file() => Ecosystem::Cargo,
                _ => continue,
            };
            let canonical = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
            if let Some(project) = found
                .iter_mut()
                .find(|project: &&mut DetectedProject| project.path == canonical)
            {
                if !project.ecosystems.contains(&ecosystem) {
                    project.ecosystems.push(ecosystem);
                }
            } else if seen.insert(canonical.clone()) {
                found.push(DetectedProject {
                    has_git: find_git(parent, root),
                    path: canonical,
                    ecosystems: vec![ecosystem],
                });
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }
}
fn allowed(entry: &DirEntry) -> bool {
    !matches!(
        entry.file_name().to_str(),
        Some(".git" | "node_modules" | "target" | ".venv" | "vendor")
    )
}
fn find_git(start: &Path, boundary: &Path) -> bool {
    start
        .ancestors()
        .take_while(|p| p.starts_with(boundary))
        .any(|p| p.join(".git").exists())
}
