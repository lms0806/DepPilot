use deppilot_integrations::validation::{ValidationCommand, run_command};
use std::{
    env, fs,
    process::exit,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

fn fixture_command() -> ValidationCommand {
    ValidationCommand {
        label: "fixture".into(),
        program: env::current_exe()
            .expect("test executable path")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "--ignored".into(),
            "--exact".into(),
            "validation_subprocess_fixture".into(),
            "--nocapture".into(),
        ],
    }
}

#[test]
#[ignore = "only run as a child process by failure-path tests"]
#[allow(clippy::exit)] // The isolated fixture must terminate without unwinding.
fn validation_subprocess_fixture() {
    let mode = fs::read_to_string("mode.txt").unwrap();
    fs::write("started", "started").unwrap();
    if mode == "forced-exit" {
        // Bypass Rust unwinding, as an externally terminated validation command would.
        exit(37);
    }
    if mode == "both-pipes" {
        let stderr = thread::spawn(|| {
            for _ in 0..512 {
                eprintln!("{}", "e".repeat(1024));
            }
            eprintln!("stderr-flood-tail");
        });
        for _ in 0..512 {
            println!("{}", "o".repeat(1024));
        }
        stderr.join().unwrap();
        return;
    }
    if mode == "wait" {
        fs::write("ready", "ready").unwrap();
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(20));
        }
        fs::write("completed", "must not finish after cancellation").unwrap();
        return;
    }
    println!("stdout-marker");
    if mode == "large" {
        for _ in 0..120 {
            println!("{}", "가".repeat(50));
        }
    }
    if mode == "secrets" {
        assert!(env::args().any(|arg| arg == "token=fixture-argument-token"));
        println!("NPM_TOKEN=fixture-private-token");
        eprintln!(
            "failed https://alice:fixture-password@registry.example/pkg?token=fixture-query-token"
        );
    }
    eprintln!("stderr-tail-marker");
    assert!(mode != "fail", "intentional fixture failure");
}

#[test]
fn cancellation_before_start_does_not_execute_command() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "fail").unwrap();
    let result = run_command(
        dir.path(),
        &fixture_command(),
        &Arc::new(AtomicBool::new(true)),
    )
    .unwrap();
    assert!(result.cancelled);
    assert!(!result.success);
    assert!(!dir.path().join("started").exists());
}

#[test]
fn missing_executable_is_an_execution_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec = fixture_command();
    spec.program = dir
        .path()
        .join("missing-executable")
        .to_string_lossy()
        .into_owned();
    assert!(run_command(dir.path(), &spec, &Arc::new(AtomicBool::new(false))).is_err());
}

#[test]
fn abrupt_process_exit_is_failure_without_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "forced-exit").unwrap();
    let result = run_command(
        dir.path(),
        &fixture_command(),
        &Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(dir.path().join("started").exists());
    assert!(!result.success);
    assert!(!result.cancelled);
}

#[test]
fn simultaneous_large_pipe_output_is_drained_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "both-pipes").unwrap();
    let result = run_command(
        dir.path(),
        &fixture_command(),
        &Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(result.success);
    assert!(!result.cancelled);
    assert!(result.output.contains("stderr-flood-tail"));
    assert!(result.output.starts_with("…출력 앞부분 생략…"));
    assert!(result.output.chars().count() < 4_100);
}

#[test]
fn subprocess_diagnostics_are_masked_without_altering_execution_arguments() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "secrets").unwrap();
    let mut spec = fixture_command();
    spec.label = "token=fixture-label-token".into();
    // The child asserts it receives the original argument, not the masked text.
    spec.args
        .extend(["--skip".into(), "token=fixture-argument-token".into()]);
    let result = run_command(dir.path(), &spec, &Arc::new(AtomicBool::new(false))).unwrap();
    assert!(result.success);
    for secret in [
        "fixture-private-token",
        "fixture-password",
        "fixture-query-token",
    ] {
        assert!(!result.output.contains(secret), "{}", result.output);
    }
    assert!(result.output.contains("stdout-marker"));
    assert!(result.output.contains("registry.example/pkg"));
    assert!(!result.command.contains("fixture-argument-token"));
    assert!(!result.label.contains("fixture-label-token"));
}

#[test]
fn nonzero_exit_preserves_stdout_and_stderr_as_failure() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "fail").unwrap();
    let result = run_command(
        dir.path(),
        &fixture_command(),
        &Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(!result.success);
    assert!(!result.cancelled);
    assert!(result.output.contains("stdout-marker"));
    assert!(result.output.contains("stderr-tail-marker"));
    assert!(result.output.contains("intentional fixture failure"));
}

#[test]
fn long_unicode_output_retains_error_tail_without_invalid_utf8() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "large").unwrap();
    let result = run_command(
        dir.path(),
        &fixture_command(),
        &Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(result.success);
    assert!(result.output.starts_with("…출력 앞부분 생략…"));
    assert!(result.output.contains("stderr-tail-marker"));
    assert!(result.output.contains('가'));
    assert!(!result.output.contains('\u{fffd}'));
    assert!(result.output.chars().count() < 4_100);
}

#[test]
fn cancellation_after_process_started_is_reported_as_cancelled_failure() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("mode.txt"), "wait").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&cancel);
    let ready = dir.path().join("ready");
    // Synchronize with the child marker rather than assuming a fixed process startup duration.
    let cancellation = thread::spawn(move || {
        let started = Instant::now();
        while !ready.exists() && started.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(10));
        }
        let started = ready.exists();
        signal.store(true, Ordering::Relaxed);
        started
    });
    let result = run_command(dir.path(), &fixture_command(), &cancel).unwrap();
    assert!(
        cancellation.join().unwrap(),
        "fixture process must start before cancellation"
    );
    assert!(result.cancelled);
    assert!(!result.success);
    assert!(
        !dir.path().join("completed").exists(),
        "cancelled process must be terminated before completing its work"
    );
}
