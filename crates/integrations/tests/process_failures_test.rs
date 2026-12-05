use deppilot_integrations::validation::{ValidationCommand, run_command};
use std::{
    env, fs,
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
fn validation_subprocess_fixture() {
    let mode = fs::read_to_string("mode.txt").unwrap();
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
        println!("{}", "가".repeat(6_000));
    }
    eprintln!("stderr-tail-marker");
    assert!(mode != "fail", "intentional fixture failure");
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
