use super::*;
use deppilot_core::{Dependency, DependencyKind};

#[test]
fn selection_identity_uses_project_id_and_dependency_kind() {
    let row = DependencyRow {
        project_id: "project-one".into(),
        project_index: 0,
        project_name: "same-name".into(),
        crate_name: None,
        manifest_path: None,
        cargo_workspace: false,
        latest: None,
        dependency: Dependency {
            name: "demo".into(),
            ecosystem: Ecosystem::Npm,
            requirement: "^1.0.0".into(),
            current_version: None,
            kind: DependencyKind::Direct,
        },
    };
    let key = dependency_selection_key(&row);
    let mut other = row.clone();
    other.project_index = 5;
    other.project_name = "renamed".into();
    assert_eq!(key, dependency_selection_key(&other));
    other.project_id = "project-two".into();
    assert_ne!(key, dependency_selection_key(&other));
    other = row;
    other.dependency.kind = DependencyKind::Development;
    assert_ne!(key, dependency_selection_key(&other));
    other.dependency.kind = DependencyKind::Direct;
    other.manifest_path = Some("member/Cargo.toml".into());
    assert_ne!(key, dependency_selection_key(&other));
    other.manifest_path = None;
    other.cargo_workspace = true;
    assert_ne!(key, dependency_selection_key(&other));
}
