use deppilot_integrations::validation::{ValidationCommand, detect_commands, run_command};
use std::{
    fs,
    sync::{Arc, atomic::AtomicBool},
};

#[test]
fn detects_only_existing_node_scripts() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("package.json"),
        r#"{"scripts":{"build":"vite build","lint":"eslint .","dev":"vite"}}"#,
    )
    .unwrap();
    fs::write(
        directory.path().join("pnpm-lock.yaml"),
        "lockfileVersion: '9.0'",
    )
    .unwrap();

    let commands = detect_commands(directory.path()).unwrap();

    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].label, "Node build");
    assert!(commands[0].program.starts_with("pnpm"));
    assert_eq!(commands[1].label, "Node lint");
}

#[test]
fn detects_cargo_workspace_validation() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("Cargo.toml"), "[workspace]").unwrap();
    fs::write(directory.path().join("Cargo.lock"), "version = 4").unwrap();

    let commands = detect_commands(directory.path()).unwrap();

    assert_eq!(commands.len(), 3);
    assert_eq!(commands[0].args, ["check", "--workspace", "--locked"]);
    assert_eq!(commands[2].label, "Cargo clippy");
}

#[test]
fn cancellation_stops_a_validation_command() {
    let directory = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(true));
    let command = ValidationCommand {
        label: "cancel test".into(),
        program: "rustc".into(),
        args: vec!["--version".into()],
    };

    let result = run_command(directory.path(), &command, &cancel).unwrap();

    assert!(result.cancelled, "the command should report cancellation");
    assert!(!result.success, "a cancelled command cannot succeed");
}

#[test]
fn pre_cancelled_command_does_not_attempt_to_spawn_program() {
    let directory = tempfile::tempdir().unwrap();
    let command = ValidationCommand {
        label: "must not start".into(),
        program: directory
            .path()
            .join("nonexistent-program")
            .to_string_lossy()
            .into_owned(),
        args: Vec::new(),
    };
    let result = run_command(directory.path(), &command, &Arc::new(AtomicBool::new(true))).unwrap();
    assert!(result.cancelled);
    assert!(!result.success);
}

#[test]
fn spawn_failure_and_invalid_working_directory_are_io_errors() {
    let directory = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let command = ValidationCommand {
        label: "missing executable".into(),
        program: directory
            .path()
            .join("nonexistent-program")
            .to_string_lossy()
            .into_owned(),
        args: Vec::new(),
    };
    assert!(run_command(directory.path(), &command, &cancel).is_err());
    let command = ValidationCommand {
        label: "invalid directory".into(),
        program: "rustc".into(),
        args: vec!["--version".into()],
    };
    assert!(
        run_command(
            &directory.path().join("missing-directory"),
            &command,
            &cancel
        )
        .is_err()
    );
}

#[test]
fn malformed_manifest_is_a_detection_error() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("package.json"), "{invalid}").unwrap();
    assert!(detect_commands(directory.path()).is_err());
}
