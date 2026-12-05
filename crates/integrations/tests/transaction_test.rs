use deppilot_integrations::transaction;
use std::{error::Error, fs, slice};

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
