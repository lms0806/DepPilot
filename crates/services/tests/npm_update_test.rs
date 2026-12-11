use deppilot_core::{DependencyKind, Ecosystem};
use deppilot_integrations::validation::ValidationResult;
use deppilot_integrations::{npm, validation::ProjectValidationResult};
use deppilot_services::{
    models::{ProjectUpgradePlan, SelectedUpdate},
    update::{UpdateExecutor, execute_npm_updates_with},
};
use deppilot_storage::config::RegisteredProject;
use deppilot_storage::config::new_project_id;
use std::{
    cell::Cell,
    fs,
    sync::{Arc, atomic::AtomicBool},
};

fn selected() -> Vec<SelectedUpdate> {
    vec![SelectedUpdate {
        pin_version: false,
        current_version: None,
        name: "demo".into(),
        version: "2.0.0".into(),
        kind: DependencyKind::Direct,
        ecosystem: Ecosystem::Npm,
        manifest_path: None,
        cargo_workspace: false,
    }]
}

#[test]
fn managers_install_from_current_manifest_without_rewriting_version_specs() {
    for manager in ["npm", "pnpm", "yarn", "bun"] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("package.json");
        fs::write(&path, r#"{"dependencies":{"demo":"~1.0.0"}}"#).unwrap();
        execute_npm_updates_with(manager, directory.path(), &selected(), |command, _| {
            assert_eq!(command.get_current_dir(), Some(directory.path()));
            let arguments = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                arguments,
                if manager == "pnpm" {
                    vec!["install", "--no-frozen-lockfile"]
                } else {
                    vec!["install"]
                }
            );
            let dependencies = npm::parse_manifest(&path).unwrap();
            assert_eq!(dependencies[0].requirement, "~2.0.0");
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn unsupported_manifest_policy_prevents_package_manager_execution() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("package.json");
    let original = r#"{"dependencies":{"demo":"workspace:*"}}"#;
    fs::write(&path, original).unwrap();
    let mut called = false;
    assert!(
        execute_npm_updates_with("npm", directory.path(), &selected(), |_, _| {
            called = true;
            Ok(())
        })
        .is_err()
    );
    assert!(!called);
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[test]
fn resolved_targets_are_pinned_before_every_package_manager_install() {
    for manager in ["npm", "pnpm", "yarn", "bun"] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("package.json");
        fs::write(
            &path,
            r#"{"dependencies":{"demo":"^1.0.0","other":"~3.0.0"}}"#,
        )
        .unwrap();
        let mut updates = selected();
        updates[0].pin_version = true;
        execute_npm_updates_with(manager, directory.path(), &updates, |_, _| {
            let manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(manifest["dependencies"]["demo"], "2.0.0");
            assert_eq!(manifest["dependencies"]["other"], "~3.0.0");
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn failed_install_or_validation_restores_original_policy_and_lockfile() {
    for install_succeeds in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("package.json");
        let lock = directory.path().join("package-lock.json");
        let original = r#"{"dependencies":{"demo":"1.0.0"}}"#;
        fs::write(&path, original).unwrap();
        fs::write(&lock, "original-lock").unwrap();
        let plan = ProjectUpgradePlan {
            index: 0,
            project: RegisteredProject {
                ssh: None,
                id: new_project_id(),
                name: "demo".into(),
                path: directory.path().to_owned(),
                enabled: true,
                detected_from: None,
            },
            manager: Some("npm".into()),
            updates: selected(),
            protected_paths: vec![path.clone(), lock.clone()],
        };
        let result = UpdateExecutor::execute_with(
            &plan,
            &Arc::new(AtomicBool::new(false)),
            |plan| {
                execute_npm_updates_with("npm", &plan.project.path, &plan.updates, |_, _| {
                    fs::write(&lock, "changed-lock").unwrap();
                    if install_succeeds {
                        Ok(())
                    } else {
                        Err("install failed".into())
                    }
                })
            },
            || ProjectValidationResult {
                project_name: "demo".into(),
                project_path: directory.path().to_owned(),
                error: None,
                commands: vec![ValidationResult {
                    label: "test".into(),
                    command: "test".into(),
                    success: false,
                    cancelled: false,
                    output: "failed".into(),
                }],
            },
        );
        assert!(!result.succeeded());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(fs::read_to_string(&lock).unwrap(), "original-lock");
    }
}

#[test]
fn pinned_install_must_match_lockfile_before_validation_and_commit() {
    for installed in [Some("2.0.0"), Some("2.1.0"), None] {
        let directory = tempfile::tempdir().unwrap();
        let manifest = directory.path().join("package.json");
        let lock = directory.path().join("package-lock.json");
        let original = r#"{"dependencies":{"demo":"^1.0.0"}}"#;
        let old_lock =
            r#"{"lockfileVersion":3,"packages":{"node_modules/demo":{"version":"1.0.0"}}}"#;
        fs::write(&manifest, original).unwrap();
        fs::write(&lock, old_lock).unwrap();
        let mut updates = selected();
        updates[0].pin_version = true;
        let plan = ProjectUpgradePlan {
            index: 0,
            project: RegisteredProject {
                ssh: None,
                id: new_project_id(),
                name: "demo".into(),
                path: directory.path().to_owned(),
                enabled: true,
                detected_from: None,
            },
            manager: Some("npm".into()),
            updates,
            protected_paths: vec![manifest.clone(), lock.clone()],
        };
        let validated = Cell::new(false);
        let result = UpdateExecutor::execute_with(
            &plan,
            &Arc::new(AtomicBool::new(false)),
            |plan| {
                execute_npm_updates_with("npm", &plan.project.path, &plan.updates, |_, _| {
                    let packages = installed.map_or_else(
                        || serde_json::json!({}),
                        |version| serde_json::json!({"node_modules/demo":{"version": version}}),
                    );
                    fs::write(
                        &lock,
                        serde_json::json!({"lockfileVersion":3,"packages":packages}).to_string(),
                    )
                    .map_err(|error| error.to_string())
                })
            },
            || {
                validated.set(true);
                ProjectValidationResult {
                    project_name: "demo".into(),
                    project_path: directory.path().to_owned(),
                    error: None,
                    commands: vec![ValidationResult {
                        label: "test".into(),
                        command: "fake test".into(),
                        success: true,
                        cancelled: false,
                        output: String::new(),
                    }],
                }
            },
        );
        if installed == Some("2.0.0") {
            assert!(result.succeeded(), "{:?}", result.error);
            assert!(validated.get());
            assert_eq!(
                npm::parse_manifest(&manifest).unwrap()[0].requirement,
                "2.0.0"
            );
        } else {
            assert!(!result.succeeded());
            assert!(!validated.get());
            assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
            assert_eq!(fs::read_to_string(&lock).unwrap(), old_lock);
        }
    }
}
