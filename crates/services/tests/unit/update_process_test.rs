use super::{UpdateExecutor, run_update_command};
use crate::models::ProjectUpgradePlan;
use deppilot_core::process::hidden_command;
use deppilot_integrations::validation::{ProjectValidationResult, ValidationCommand, run_command};
use deppilot_storage::config::RegisteredProject;
use std::{
    env, fs,
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const ORIGINAL: &[u8] = b"original manifest\r\n";
const UPDATE_FIXTURE: &str = "update::tests::update_subprocess_fixture";
const VALIDATION_FIXTURE: &str = "update::tests::validation_subprocess_fixture";

fn command(root: &Path, fixture: &str) -> Command {
    let mut command = hidden_command(env::current_exe().unwrap());
    command
        .current_dir(root)
        .args(["--ignored", "--exact", fixture, "--nocapture"]);
    command
}

#[test]
#[ignore = "executed in a child process by update transaction tests"]
fn update_subprocess_fixture() {
    fs::write("Cargo.toml", "updated manifest").unwrap();
    fs::write("Cargo.lock", "generated lock").unwrap();
    println!("install-stdout-marker");
    eprintln!("install-stderr-marker");
    fs::write("ready", "ready").unwrap();
    let mode = fs::read_to_string("mode").unwrap();
    if mode == "wait" {
        thread::sleep(Duration::from_secs(5));
        fs::write("completed", "unexpected completion").unwrap();
    }
    assert_ne!(mode, "fail", "intentional install failure");
}

#[test]
#[ignore = "executed in a child process by update transaction tests"]
fn validation_subprocess_fixture() {
    assert_eq!(
        fs::read_to_string("Cargo.toml").unwrap(),
        "updated manifest"
    );
    assert_eq!(fs::read_to_string("Cargo.lock").unwrap(), "generated lock");
    fs::write("validated", "validated").unwrap();
    println!("validation-output-marker");
    assert_ne!(fs::read_to_string("mode").unwrap(), "validation-fail");
}

fn execute(root: &Path, cancel: &Arc<AtomicBool>) -> ProjectValidationResult {
    let plan = ProjectUpgradePlan {
        index: 0,
        project: RegisteredProject {
            ssh: None,
            id: "fixture".into(),
            name: "fixture".into(),
            path: root.to_owned(),
            enabled: true,
            detected_from: None,
        },
        manager: None,
        updates: Vec::new(),
        protected_paths: vec![root.join("Cargo.toml"), root.join("Cargo.lock")],
    };
    UpdateExecutor::execute_with(
        &plan,
        cancel,
        |_| run_update_command(command(root, UPDATE_FIXTURE), "fixture install", cancel),
        || {
            let validation = ValidationCommand {
                label: "fixture validation".into(),
                program: env::current_exe().unwrap().to_string_lossy().into_owned(),
                args: vec![
                    "--ignored".into(),
                    "--exact".into(),
                    VALIDATION_FIXTURE.into(),
                    "--nocapture".into(),
                ],
            };
            ProjectValidationResult {
                project_name: "fixture".into(),
                project_path: root.to_owned(),
                error: None,
                commands: vec![run_command(root, &validation, cancel).unwrap()],
            }
        },
    )
}

fn setup(mode: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), ORIGINAL).unwrap();
    fs::write(dir.path().join("mode"), mode).unwrap();
    dir
}

fn assert_restored(root: &Path) {
    assert_eq!(fs::read(root.join("Cargo.toml")).unwrap(), ORIGINAL);
    assert!(!root.join("Cargo.lock").exists());
}

#[test]
fn successful_install_and_validation_processes_keep_updated_files() {
    let dir = setup("success");
    let result = execute(dir.path(), &Arc::new(AtomicBool::new(false)));
    assert!(result.succeeded(), "{:?}", result.error);
    assert!(dir.path().join("ready").exists(), "install process ran");
    assert!(
        dir.path().join("validated").exists(),
        "validation process ran"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
        "updated manifest"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Cargo.lock")).unwrap(),
        "generated lock"
    );
    assert!(
        result.commands[0]
            .output
            .contains("validation-output-marker")
    );
}

#[test]
fn failed_install_process_restores_files_and_skips_validation() {
    let dir = setup("fail");
    let result = execute(dir.path(), &Arc::new(AtomicBool::new(false)));
    assert!(!result.succeeded());
    let error = result.error.unwrap();
    assert!(error.contains("install-stdout-marker"));
    assert!(error.contains("install-stderr-marker"));
    assert!(error.contains("intentional install failure"));
    assert!(result.commands.is_empty());
    assert!(!dir.path().join("validated").exists());
    assert_restored(dir.path());
}

#[test]
fn failed_validation_process_restores_files_and_preserves_diagnostics() {
    let dir = setup("validation-fail");
    let result = execute(dir.path(), &Arc::new(AtomicBool::new(false)));
    assert!(!result.succeeded());
    assert!(dir.path().join("validated").exists());
    assert!(!result.commands[0].success);
    assert!(
        result.commands[0]
            .output
            .contains("validation-output-marker")
    );
    assert_restored(dir.path());
}

#[test]
fn running_install_cancellation_terminates_process_before_rollback() {
    let dir = setup("wait");
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&cancel);
    let ready = dir.path().join("ready");
    let cancellation = thread::spawn(move || {
        let started = Instant::now();
        while !ready.exists() && started.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(10));
        }
        let observed = ready.exists();
        signal.store(true, Ordering::Relaxed);
        observed
    });
    let result = execute(dir.path(), &cancel);
    assert!(
        cancellation.join().unwrap(),
        "child reached the installation phase"
    );
    assert!(!result.succeeded());
    assert!(result.error.unwrap().contains("업데이트를 중단했습니다"));
    assert!(
        !dir.path().join("completed").exists(),
        "child was terminated instead of finishing"
    );
    assert!(!dir.path().join("validated").exists());
    assert_restored(dir.path());
}
