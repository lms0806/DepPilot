use deppilot_integrations::validation::{ValidationCommand, ValidationResult};
use deppilot_services::validation::{ValidationBackend, ValidationRunner};
use std::{
    cell::RefCell,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct FakeValidation {
    commands: Result<Vec<ValidationCommand>, String>,
    executed: RefCell<Vec<String>>,
    fail_first: bool,
    cancel_after_first: bool,
    execution_error: bool,
    cancelled_result: bool,
}

impl Default for FakeValidation {
    fn default() -> Self {
        Self {
            commands: Ok(["check", "test", "lint"]
                .into_iter()
                .map(|label| ValidationCommand {
                    label: label.into(),
                    program: "fake".into(),
                    args: vec![label.into()],
                })
                .collect()),
            executed: RefCell::new(Vec::new()),
            fail_first: false,
            cancel_after_first: false,
            execution_error: false,
            cancelled_result: false,
        }
    }
}

impl ValidationBackend for FakeValidation {
    fn detect(&self, _: &Path) -> Result<Vec<ValidationCommand>, String> {
        self.commands.clone()
    }
    fn execute(
        &self,
        _: &Path,
        command: &ValidationCommand,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ValidationResult, String> {
        self.executed.borrow_mut().push(command.label.clone());
        if self.execution_error {
            return Err("spawn failed".into());
        }
        if self.cancel_after_first {
            cancel.store(true, Ordering::Relaxed);
        }
        Ok(ValidationResult {
            label: command.label.clone(),
            command: "fake".into(),
            success: !(self.fail_first && command.label == "check"),
            cancelled: self.cancelled_result,
            output: "log".into(),
        })
    }
}

#[test]
fn reports_progress_and_runs_all_commands_on_success() {
    let backend = FakeValidation::default();
    let mut progress = Vec::new();
    let result = ValidationRunner::run_with(
        "demo",
        Path::new("."),
        &Arc::new(AtomicBool::new(false)),
        true,
        |label| progress.push(label.to_owned()),
        &backend,
    );
    assert!(result.succeeded());
    assert_eq!(progress, ["check", "test", "lint"]);
    assert_eq!(backend.executed.into_inner(), progress);
}

#[test]
fn update_validation_stops_at_first_failure_but_manual_validation_continues() {
    for (fail_fast, expected) in [(true, 1), (false, 3)] {
        let backend = FakeValidation {
            fail_first: true,
            ..FakeValidation::default()
        };
        let result = ValidationRunner::run_with(
            "demo",
            Path::new("."),
            &Arc::new(AtomicBool::new(false)),
            fail_fast,
            |_| {},
            &backend,
        );
        assert!(!result.succeeded());
        assert_eq!(result.commands.len(), expected);
    }
}

#[test]
fn cancellation_after_one_success_is_not_reported_as_success() {
    let backend = FakeValidation {
        cancel_after_first: true,
        ..FakeValidation::default()
    };
    let result = ValidationRunner::run_with(
        "demo",
        Path::new("."),
        &Arc::new(AtomicBool::new(false)),
        false,
        |_| {},
        &backend,
    );
    assert_eq!(result.commands.len(), 1);
    assert!(!result.succeeded());
    assert!(result.error.is_some());
}

#[test]
fn pre_cancelled_validation_does_not_start_commands() {
    let backend = FakeValidation::default();
    let result = ValidationRunner::run_with(
        "demo",
        Path::new("."),
        &Arc::new(AtomicBool::new(true)),
        false,
        |_| {},
        &backend,
    );
    assert!(!result.succeeded());
    assert!(backend.executed.borrow().is_empty());
}

#[test]
fn missing_commands_and_detection_errors_are_failures() {
    for commands in [Ok(Vec::new()), Err("invalid manifest".into())] {
        let backend = FakeValidation {
            commands,
            ..FakeValidation::default()
        };
        let result = ValidationRunner::run_with(
            "demo",
            Path::new("."),
            &Arc::new(AtomicBool::new(false)),
            true,
            |_| {},
            &backend,
        );
        assert!(!result.succeeded());
        assert!(result.error.is_some());
        assert!(backend.executed.borrow().is_empty());
    }
}

#[test]
fn command_spawn_error_stops_remaining_commands() {
    let backend = FakeValidation {
        execution_error: true,
        ..FakeValidation::default()
    };
    let result = ValidationRunner::run_with(
        "demo",
        Path::new("."),
        &Arc::new(AtomicBool::new(false)),
        false,
        |_| {},
        &backend,
    );
    assert_eq!(result.error.as_deref(), Some("spawn failed"));
    assert_eq!(backend.executed.borrow().len(), 1);
}

#[test]
fn cancellation_from_progress_callback_prevents_command_execution() {
    let backend = FakeValidation::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = ValidationRunner::run_with(
        "demo",
        Path::new("."),
        &cancel,
        true,
        |_| cancel.store(true, Ordering::Relaxed),
        &backend,
    );
    assert!(!result.succeeded());
    assert!(backend.executed.borrow().is_empty());
}

#[test]
fn cancelled_command_is_never_a_success_even_if_exit_code_was_zero() {
    let backend = FakeValidation {
        cancelled_result: true,
        ..FakeValidation::default()
    };
    let result = ValidationRunner::run_with(
        "demo",
        Path::new("."),
        &Arc::new(AtomicBool::new(false)),
        false,
        |_| {},
        &backend,
    );
    assert_eq!(result.commands.len(), 1);
    assert!(!result.succeeded());
}
