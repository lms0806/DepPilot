use deppilot_core::{Dependency, DependencyKind, Ecosystem, Vulnerability};
use deppilot_storage::config::RegisteredProject;
use std::path::PathBuf;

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
