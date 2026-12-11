use deppilot_services::scan;
use deppilot_storage::config::{RegisteredProject, new_project_id};
use std::fs;

#[test]
fn scans_dependencies_without_ui_and_retains_project_identity() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"dependencies":{"demo":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("package-lock.json"),
        r#"{"packages":{"node_modules/demo":{"version":"1.2.0"}}}"#,
    )
    .unwrap();
    let project = RegisteredProject {
        ssh: None,
        id: new_project_id(),
        name: "demo-project".into(),
        path: dir.path().to_owned(),
        enabled: true,
        detected_from: None,
    };
    let (rows, errors) = scan::project_dependencies(4, &project);
    assert!(errors.is_empty());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].project_index, 4);
    assert_eq!(rows[0].project_id, project.id);
    assert_eq!(rows[0].project_name, "demo-project");
    assert_eq!(rows[0].dependency.current_version.as_deref(), Some("1.2.0"));
}

#[test]
fn malformed_manifest_is_returned_as_project_scoped_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "invalid").unwrap();
    let project = RegisteredProject {
        ssh: None,
        id: new_project_id(),
        name: "broken-project".into(),
        path: dir.path().to_owned(),
        enabled: true,
        detected_from: None,
    };
    let (rows, errors) = scan::project_dependencies(0, &project);
    assert!(rows.is_empty());
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("broken-project: package.json"));
}

#[test]
fn corrupt_lockfile_preserves_dependency_rows_but_does_not_invent_installed_versions() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"dependencies":{"demo":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("package-lock.json"), "invalid").unwrap();
    let project = RegisteredProject {
        ssh: None,
        id: new_project_id(),
        name: "broken-lock".into(),
        path: dir.path().to_owned(),
        enabled: true,
        detected_from: None,
    };
    let (rows, errors) = scan::project_dependencies(0, &project);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].dependency.current_version.is_none());
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("broken-lock: package-lock.json"));
}

#[test]
fn failed_cargo_parse_does_not_discard_successful_node_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"dependencies":{"demo":"^1.0.0"}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Cargo.toml"), "[broken").unwrap();
    fs::write(dir.path().join("Cargo.lock"), "version = 4").unwrap();
    let project = RegisteredProject {
        ssh: None,
        id: new_project_id(),
        name: "mixed-project".into(),
        path: dir.path().to_owned(),
        enabled: true,
        detected_from: None,
    };
    let (rows, errors) = scan::project_dependencies(0, &project);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].dependency.name, "demo");
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("mixed-project: Cargo workspace"));
}
