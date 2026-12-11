use deppilot_core::{DependencyKind, Ecosystem, process::hidden_command};
use deppilot_integrations::validation::{ProjectValidationResult, ValidationResult};
use deppilot_services::{
    models::{DependencyRow, ProjectUpgradePlan, SelectedUpdate},
    update::{UpdateExecutor, UpdatePlanner},
};
use deppilot_storage::config::{RegisteredProject, new_project_id};
use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn project(path: &Path) -> RegisteredProject {
    RegisteredProject {
        ssh: None,
        id: new_project_id(),
        name: "demo".into(),
        path: path.to_owned(),
        enabled: true,
        detected_from: None,
    }
}

fn plan(path: &Path) -> ProjectUpgradePlan {
    ProjectUpgradePlan {
        index: 0,
        project: project(path),
        manager: None,
        updates: Vec::new(),
        protected_paths: vec![path.join("Cargo.toml"), path.join("Cargo.lock")],
    }
}

fn checked(path: &Path, success: bool) -> ProjectValidationResult {
    ProjectValidationResult {
        project_name: "demo".into(),
        project_path: path.to_owned(),
        error: None,
        commands: vec![ValidationResult {
            label: "test".into(),
            command: "fake test".into(),
            success,
            cancelled: false,
            output: "test log".into(),
        }],
    }
}

fn modify(plan: &ProjectUpgradePlan) -> Result<(), String> {
    fs::write(plan.project.path.join("Cargo.toml"), "updated").map_err(|e| e.to_string())?;
    fs::write(plan.project.path.join("Cargo.lock"), "new lock").map_err(|e| e.to_string())
}

#[test]
fn commits_only_after_validation_observes_updated_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "original").unwrap();
    let plan = plan(dir.path());
    let cancel = Arc::new(AtomicBool::new(false));
    let result = UpdateExecutor::execute_with(&plan, &cancel, modify, || {
        assert_eq!(
            fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
            "updated"
        );
        checked(dir.path(), true)
    });
    assert!(result.succeeded());
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.lock")).unwrap(),
        "new lock"
    );
}

#[test]
fn failed_validation_restores_files_and_preserves_command_output() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), b"original\r\n").unwrap();
    let result = UpdateExecutor::execute_with(
        &plan(dir.path()),
        &Arc::new(AtomicBool::new(false)),
        modify,
        || checked(dir.path(), false),
    );
    assert!(!result.succeeded());
    assert!(result.error.as_deref().unwrap().contains("복원했습니다"));
    assert_eq!(result.commands[0].output, "test log");
    assert_eq!(
        fs::read(dir.path().join("Cargo.toml")).unwrap(),
        b"original\r\n"
    );
    assert!(!dir.path().join("Cargo.lock").exists());
}

#[test]
fn partial_update_failure_rolls_back_without_running_validation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "original").unwrap();
    let mut validated = false;
    let result = UpdateExecutor::execute_with(
        &plan(dir.path()),
        &Arc::new(AtomicBool::new(false)),
        |plan| {
            modify(plan)?;
            Err("second package failed".into())
        },
        || {
            validated = true;
            checked(dir.path(), true)
        },
    );
    assert!(!validated);
    assert!(
        result
            .error
            .as_deref()
            .unwrap()
            .contains("second package failed")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
        "original"
    );
    assert!(!dir.path().join("Cargo.lock").exists());
}

#[test]
fn cancellation_after_validation_rolls_back_even_when_commands_passed() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "original").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = UpdateExecutor::execute_with(&plan(dir.path()), &cancel, modify, || {
        cancel.store(true, Ordering::Relaxed);
        checked(dir.path(), true)
    });
    assert!(!result.succeeded());
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
        "original"
    );
}

#[test]
fn cancelled_transaction_never_starts_package_manager() {
    let dir = tempfile::tempdir().unwrap();
    let mut updated = false;
    let mut validated = false;
    let result = UpdateExecutor::execute_with(
        &plan(dir.path()),
        &Arc::new(AtomicBool::new(true)),
        |_| {
            updated = true;
            Ok(())
        },
        || {
            validated = true;
            checked(dir.path(), true)
        },
    );
    assert!(!updated);
    assert!(!validated);
    assert!(!result.succeeded());
}

#[test]
fn planner_protects_selected_files_and_rejects_existing_changes() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["init"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "initial",
        ],
    ] {
        if args[0] == "add" {
            fs::write(dir.path().join("package.json"), "{}").unwrap();
            fs::write(dir.path().join("pnpm-lock.yaml"), "original").unwrap();
        }
        assert!(
            hidden_command("git")
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let selection = || {
        vec![SelectedUpdate {
            pin_version: false,
            current_version: None,
            name: "demo".into(),
            version: "2.0.0".into(),
            ecosystem: Ecosystem::Npm,
            kind: DependencyKind::Direct,
            manifest_path: None,
            cargo_workspace: false,
        }]
    };
    let prepared = UpdatePlanner::prepare(3, project(dir.path()), selection())
        .ok()
        .unwrap();
    assert_eq!(prepared.index, 3);
    assert_eq!(prepared.manager.as_deref(), Some("pnpm"));
    assert!(
        prepared
            .protected_paths
            .contains(&dir.path().join("package.json"))
    );
    assert!(
        prepared
            .protected_paths
            .contains(&dir.path().join("pnpm-lock.yaml"))
    );
    assert!(
        prepared
            .protected_paths
            .contains(&dir.path().join("npm-shrinkwrap.json"))
    );
    fs::write(dir.path().join("unrelated.txt"), "unrelated").unwrap();
    assert!(UpdatePlanner::prepare(3, project(dir.path()), selection()).is_ok());
    fs::write(dir.path().join("package.json"), "changed").unwrap();
    assert!(UpdatePlanner::prepare(3, project(dir.path()), selection()).is_err());
}

#[test]
fn planner_rejects_empty_selection_and_cargo_without_manifest() {
    let dir = tempfile::tempdir().unwrap();
    assert!(UpdatePlanner::prepare(0, project(dir.path()), Vec::new()).is_err());
    assert!(
        UpdatePlanner::prepare(
            0,
            project(dir.path()),
            vec![SelectedUpdate {
                pin_version: false,
                current_version: None,
                name: "demo".into(),
                version: "1.0.0".into(),
                ecosystem: Ecosystem::Cargo,
                kind: DependencyKind::Direct,
                manifest_path: None,
                cargo_workspace: false,
            }]
        )
        .is_err()
    );
}

#[test]
fn planner_requires_latest_version_before_creating_update_plan() {
    let dir = tempfile::tempdir().unwrap();
    let row = DependencyRow {
        project_id: "project-demo".into(),
        project_index: 0,
        project_name: "demo".into(),
        crate_name: None,
        manifest_path: None,
        cargo_workspace: false,
        latest: None,
        dependency: deppilot_core::Dependency {
            name: "demo".into(),
            ecosystem: Ecosystem::Npm,
            kind: DependencyKind::Direct,
            requirement: "^1.0.0".into(),
            current_version: Some("1.0.0".into()),
        },
    };
    let result = UpdatePlanner::from_rows(0, project(dir.path()), [&row]);
    assert!(result.err().unwrap().contains("최신 버전"));
}

#[test]
fn cancellation_after_update_rolls_back_before_starting_validation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "original").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut validated = false;
    let result = UpdateExecutor::execute_with(
        &plan(dir.path()),
        &cancel,
        |plan| {
            modify(plan)?;
            cancel.store(true, Ordering::Relaxed);
            Ok(())
        },
        || {
            validated = true;
            checked(dir.path(), true)
        },
    );
    assert!(!validated);
    assert!(!result.succeeded());
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
        "original"
    );
    assert!(!dir.path().join("Cargo.lock").exists());
}

#[test]
fn missing_validation_commands_cannot_commit_updated_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "original").unwrap();
    let result = UpdateExecutor::execute_with(
        &plan(dir.path()),
        &Arc::new(AtomicBool::new(false)),
        modify,
        || {
            let mut result = checked(dir.path(), true);
            result.commands.clear();
            result
        },
    );
    assert!(!result.succeeded());
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
        "original"
    );
}

#[test]
fn service_propagates_backup_error_without_starting_update_or_validation() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan(dir.path());
    fs::create_dir(dir.path().join("Cargo.toml")).unwrap();
    plan.protected_paths
        .push(dir.path().join("additional.lock"));
    let mut updated = false;
    let mut validated = false;
    let result = UpdateExecutor::execute_with(
        &plan,
        &Arc::new(AtomicBool::new(false)),
        |_| {
            updated = true;
            Ok(())
        },
        || {
            validated = true;
            checked(dir.path(), true)
        },
    );
    assert!(!updated);
    assert!(!validated);
    assert!(!result.succeeded());
    assert!(result.error.as_deref().unwrap().contains("백업 실패"));
}
