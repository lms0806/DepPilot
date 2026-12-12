use deppilot_services::scan;
use deppilot_storage::config::{RegisteredProject, new_project_id};
use std::fs;

#[test]
fn workspace_members_use_root_lock_even_for_member_only_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        "[workspace]\nmembers=['first', 'second']\nresolver='2'\n",
    )
    .unwrap();
    for member in ["first", "second"] {
        let path = dir.path().join(member);
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join("src/lib.rs"), "").unwrap();
        fs::write(
            path.join("Cargo.toml"),
            format!(
                "[package]\nname='{member}'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nserde='1'\n"
            ),
        )
        .unwrap();
    }
    // One stale member lock and one malformed member lock must both be ignored.
    let stale = "version=4\n[[package]]\nname='serde'\nversion='1.0.100'\n";
    fs::write(dir.path().join("first/Cargo.lock"), stale).unwrap();
    fs::write(dir.path().join("second/Cargo.lock"), "not valid TOML").unwrap();
    fs::write(
        dir.path().join("Cargo.lock"),
        "version=4\n[[package]]\nname='serde'\nversion='1.0.230'\n",
    )
    .unwrap();
    let project = RegisteredProject {
        ssh: None,
        id: new_project_id(),
        name: "workspace".into(),
        path: dir.path().to_owned(),
        enabled: true,
        detected_from: None,
    };

    let (rows, errors) = scan::project_dependencies(0, &project);

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(rows.len(), 2);
    for member in ["first", "second"] {
        let row = rows
            .iter()
            .find(|row| row.crate_name.as_deref() == Some(member))
            .unwrap();
        assert_eq!(row.dependency.name, "serde");
        assert_eq!(row.dependency.current_version.as_deref(), Some("1.0.230"));
    }
    assert_eq!(
        fs::read_to_string(dir.path().join("first/Cargo.lock")).unwrap(),
        stale
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("second/Cargo.lock")).unwrap(),
        "not valid TOML"
    );
}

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
