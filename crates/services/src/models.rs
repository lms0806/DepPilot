use deppilot_core::{Dependency, DependencyKind, Ecosystem, Vulnerability};
use deppilot_storage::config::RegisteredProject;
use std::path::PathBuf;

/// Stable identity within a registered project, independent of display order/version.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DependencyIdentity {
    pub project_id: String,
    pub manifest_path: Option<PathBuf>,
    pub crate_name: Option<String>,
    pub cargo_workspace: bool,
    pub ecosystem: Ecosystem,
    pub kind: DependencyKind,
    pub name: String,
}

impl DependencyRow {
    pub fn identity(&self) -> DependencyIdentity {
        DependencyIdentity {
            project_id: self.project_id.clone(),
            manifest_path: self.manifest_path.clone(),
            crate_name: self.crate_name.clone(),
            cargo_workspace: self.cargo_workspace,
            ecosystem: self.dependency.ecosystem,
            kind: self.dependency.kind,
            name: self.dependency.name.clone(),
        }
    }
}

impl DependencyIdentity {
    pub fn matches_update(&self, update: &SelectedUpdate) -> bool {
        self.name == update.name
            && self.ecosystem == update.ecosystem
            && self.kind == update.kind
            && self.manifest_path == update.manifest_path
            && self.cargo_workspace == update.cargo_workspace
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanStatus {
    Completed,
    Failed(String),
    Skipped { reason: String },
}

#[derive(Debug, Clone)]
pub struct ScanCheck {
    pub project_id: String,
    pub project_name: String,
    pub dependency: Option<DependencyIdentity>,
    pub request: &'static str,
    pub status: ScanStatus,
}

#[derive(Clone)]
pub struct DependencyRow {
    pub project_id: String,
    pub project_index: usize,
    pub project_name: String,
    pub crate_name: Option<String>,
    pub manifest_path: Option<PathBuf>,
    pub cargo_workspace: bool,
    pub dependency: Dependency,
    pub latest: Option<String>,
}

#[derive(Clone)]
pub struct SecurityFinding {
    pub current_version: Option<String>,
    pub project_id: String,
    pub project_name: String,
    pub crate_name: Option<String>,
    pub dependency_name: String,
    pub vulnerability: Vulnerability,
}

pub struct ProjectUpgradePlan {
    pub index: usize,
    pub project: RegisteredProject,
    pub manager: Option<String>,
    pub updates: Vec<SelectedUpdate>,
    pub protected_paths: Vec<PathBuf>,
}

#[derive(Clone)]
pub struct RequestFailure {
    pub project_id: String,
    pub project_name: String,
    pub crate_name: Option<String>,
    pub dependency_name: String,
    pub request: &'static str,
    pub message: String,
}

#[derive(Debug)]
pub struct SelectedUpdate {
    /// Pin the resolved target instead of retaining the manifest's range operator.
    pub pin_version: bool,
    pub current_version: Option<String>,
    pub name: String,
    pub version: String,
    pub kind: DependencyKind,
    pub ecosystem: Ecosystem,
    pub manifest_path: Option<PathBuf>,
    pub cargo_workspace: bool,
}
