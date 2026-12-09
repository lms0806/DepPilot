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
    fs,
    sync::{Arc, atomic::AtomicBool},
};

fn selected() -> Vec<SelectedUpdate> {
    vec![SelectedUpdate {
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
