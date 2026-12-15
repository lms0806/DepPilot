use deppilot_integrations::transaction;
use std::{error::Error, fs, panic::catch_unwind, slice};

#[test]
fn restores_all_files_and_removes_new_lock_on_validation_failure() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let manifest = dir.path().join("Cargo.toml");
    let lock = dir.path().join("Cargo.lock");
    let new_lock = dir.path().join("package-lock.json");
    fs::write(&manifest, b"original manifest\r\n")?;
    fs::write(&lock, b"original lock")?;
    let result: Result<(), String> =
        transaction::run(&[manifest.clone(), lock.clone(), new_lock.clone()], || {
            fs::write(&manifest, "updated").map_err(|e| e.to_string())?;
            fs::write(&lock, "updated").map_err(|e| e.to_string())?;
            fs::write(&new_lock, "created").map_err(|e| e.to_string())?;
            Err("test failed".into())
        });
    assert!(result.is_err());
    assert_eq!(fs::read(&manifest)?, b"original manifest\r\n");
    assert_eq!(fs::read(&lock)?, b"original lock");
    assert!(!new_lock.exists());
    Ok(())
}

#[test]
fn keeps_changes_only_when_operation_succeeds() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let manifest = dir.path().join("package.json");
    fs::write(&manifest, "original")?;
    transaction::run(slice::from_ref(&manifest), || {
        fs::write(&manifest, "updated").map_err(|e| e.to_string())
    })?;
    assert_eq!(fs::read_to_string(manifest)?, "updated");
    Ok(())
}

#[test]
fn backup_failure_prevents_operation() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let mut ran = false;
    let result = transaction::run(&[dir.path().to_owned()], || {
        ran = true;
        Ok(())
    });
    assert!(result.is_err());
    assert!(!ran);
    Ok(())
}

#[test]
fn later_backup_failure_does_not_run_operation_or_change_earlier_files() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("Cargo.toml");
    fs::write(&manifest, "original").unwrap();
    let mut ran = false;
    let result = transaction::run(&[manifest.clone(), dir.path().to_owned()], || {
        ran = true;
        Ok(())
    });
    assert!(!ran);
    assert!(result.unwrap_err().contains("백업 실패"));
    assert_eq!(fs::read_to_string(manifest).unwrap(), "original");
}

#[test]
fn rollback_continues_after_one_restore_fails_and_reports_both_errors() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("Cargo.toml");
    let lock = dir.path().join("Cargo.lock");
    fs::write(&manifest, "manifest").unwrap();
    fs::write(&lock, "lock").unwrap();
    let result: Result<(), String> = transaction::run(&[manifest.clone(), lock.clone()], || {
        // Only remove the exact temporary fixture file, then block its restoration with a directory.
        fs::remove_file(&manifest).map_err(|error| error.to_string())?;
        fs::create_dir(&manifest).map_err(|error| error.to_string())?;
        fs::write(&lock, "changed").map_err(|error| error.to_string())?;
        Err("validation failed".into())
    });
    let error = result.unwrap_err();
    assert!(error.contains("validation failed"));
    assert!(error.contains("복원 실패"));
    assert!(error.contains("Cargo.toml"));
    assert!(!error.contains("복원했습니다"));
    assert_eq!(fs::read_to_string(lock).unwrap(), "lock");
}

#[test]
fn absent_file_that_was_never_created_does_not_cause_rollback_error() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("Cargo.lock");
    let result: Result<(), String> =
        transaction::run(slice::from_ref(&lock), || Err("update failed".into()));
    assert!(result.unwrap_err().contains("복원했습니다"));
    assert!(!lock.exists());
}

#[test]
fn new_directory_instead_of_lockfile_is_reported_as_rollback_failure() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("Cargo.lock");
    let result: Result<(), String> = transaction::run(slice::from_ref(&lock), || {
        fs::create_dir(&lock).map_err(|error| error.to_string())?;
        Err("update failed".into())
    });
    assert!(result.unwrap_err().contains("복원 실패"));
    assert!(lock.is_dir());
}

#[test]
fn interrupted_operation_can_be_recovered_without_losing_current_edits() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("package.json");
    let lock = dir.path().join("package-lock.json");
    fs::write(&manifest, b"original\r\n").unwrap();
    let interrupted = catch_unwind(|| {
        let _: Result<(), String> = transaction::run(&[manifest.clone(), lock.clone()], || {
            fs::write(&manifest, "interrupted").unwrap();
            fs::write(&lock, "new lock").unwrap();
            panic!("simulate abrupt interruption");
        });
    });
    assert!(interrupted.is_err());
    let journal = dir.path().join(".deppilot-update-recovery.json");
    assert!(journal.exists());
    let mut ran = false;
    assert!(
        transaction::run(slice::from_ref(&manifest), || {
            ran = true;
            Ok(())
        })
        .is_err()
    );
    assert!(!ran);
    fs::write(&manifest, "user edit after interruption").unwrap();
    transaction::recover(&journal).unwrap();
    assert_eq!(fs::read(&manifest).unwrap(), b"original\r\n");
    assert!(!lock.exists());
    assert!(!journal.exists());
    let preserved = fs::read_to_string(journal.with_extension("before-recovery.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&preserved).unwrap();
    assert_eq!(
        value[0]["contents"],
        serde_json::json!(b"user edit after interruption".to_vec())
    );
}
