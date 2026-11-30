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
            let ecosystem = match entry.file_name().to_str() {
                Some("package.json") => Ecosystem::Npm,
                Some("Cargo.toml") => Ecosystem::Cargo,
                _ => continue,
            };
            let Some(parent) = entry.path().parent() else {
                continue;
            };
            let canonical = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
            if let Some(index) = found
                .iter()
                .position(|p: &DetectedProject| p.path == canonical)
            {
                if !found[index].ecosystems.contains(&ecosystem) {
                    found[index].ecosystems.push(ecosystem);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn detects_and_ignores_build_dirs() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("package.json"), "{}").unwrap();
        fs::create_dir(d.path().join("target")).unwrap();
        fs::write(d.path().join("target/Cargo.toml"), "").unwrap();
        let r = ProjectScanner::new(Default::default()).scan(d.path());
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].ecosystems, vec![Ecosystem::Npm]);
    }
}
