use crate::Ecosystem;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, hash_map::Entry},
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
    pub same_file_system: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanWarning {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub projects: Vec<DetectedProject>,
    pub warnings: Vec<ScanWarning>,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_depth: 8,
            same_file_system: false,
        }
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
        self.scan_with_report(root).projects
    }
    pub fn scan_with_report(&self, root: &Path) -> ScanReport {
        let mut found: HashMap<PathBuf, DetectedProject> = HashMap::new();
        let mut warnings = Vec::new();
        for entry in WalkDir::new(root)
            .max_depth(self.options.max_depth)
            .same_file_system(self.options.same_file_system)
            .into_iter()
            .filter_entry(allowed)
        {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    warnings.push(ScanWarning {
                        path: error.path().unwrap_or(root).to_path_buf(),
                        message: error.to_string(),
                    });
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let Some(parent) = entry.path().parent() else {
                continue;
            };
            let ecosystem = match entry.file_name().to_str() {
                Some("package.json") => Ecosystem::Npm,
                Some("Cargo.toml") if parent.join("Cargo.lock").is_file() => Ecosystem::Cargo,
                _ => continue,
            };
            let canonical = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
            match found.entry(canonical.clone()) {
                Entry::Occupied(mut project) => {
                    let ecosystems = &mut project.get_mut().ecosystems;
                    if !ecosystems.contains(&ecosystem) {
                        ecosystems.push(ecosystem);
                    }
                }
                Entry::Vacant(project) => {
                    project.insert(DetectedProject {
                        has_git: find_git(parent, root),
                        path: canonical,
                        ecosystems: vec![ecosystem],
                    });
                }
            }
        }
        let mut found = found.into_values().collect::<Vec<_>>();
        for project in &mut found {
            project.ecosystems.sort_by_key(|ecosystem| match ecosystem {
                Ecosystem::Npm => 0,
                Ecosystem::Cargo => 1,
            });
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        ScanReport {
            projects: found,
            warnings,
        }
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
