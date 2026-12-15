//! Durable, file-scoped transactions; script side effects are not reverted.
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    path: PathBuf,
    contents: Option<Vec<u8>>,
}

fn capture(paths: &[PathBuf]) -> Result<Vec<Snapshot>, String> {
    paths
        .iter()
        .map(|path| {
            let parent = path.parent().ok_or("Invalid backup path")?;
            let path = fs::canonicalize(parent)
                .map_err(|e| e.to_string())?
                .join(path.file_name().ok_or("Invalid backup filename")?);
            if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
                return Err(format!(
                    "{} 백업 실패: regular file required",
                    path.display()
                ));
            }
            let contents = match fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(format!("{} 백업 실패: {e}", path.display())),
            };
            Ok(Snapshot { path, contents })
        })
        .collect()
}

fn persist(path: &Path, snapshots: &[Snapshot]) -> Result<fs::File, String> {
    let bytes = serde_json::to_vec(snapshots).map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            format!(
                "{}: {e} (미완료 기록이 있으면 --recover-update로 복구하세요)",
                path.display()
            )
        })?;
    file.try_lock().map_err(|e| e.to_string())?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(file)
}

fn registry() -> Result<PathBuf, String> {
    let root = ProjectDirs::from("dev", "DepPilot", "DepPilot")
        .ok_or("Cannot locate recovery directory")?
        .config_dir()
        .join("update-recovery");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(root)
}

/// Recover registered interrupted transactions before scans or updates start.
/// Active transactions in another app instance remain locked and are skipped.
pub fn recover_pending() -> Vec<String> {
    recover_registered(registry())
}

fn recover_registered(root: Result<PathBuf, String>) -> Vec<String> {
    match root.and_then(|root| fs::read_dir(root).map_err(|e| e.to_string())) {
        Ok(entries) => entries
            .map(|entry| {
                let entry = entry.map_err(|e| e.to_string())?;
                let journal: PathBuf =
                    serde_json::from_slice(&fs::read(entry.path()).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                if journal.exists() {
                    recover(&journal)?;
                }
                fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                Ok("중단된 업데이트를 자동 복구했습니다".to_owned())
            })
            .map(|result: Result<String, String>| {
                result.unwrap_or_else(|e| format!("자동 복구 보류/실패: {e}"))
            })
            .collect(),
        Err(error) => vec![format!("자동 복구 확인 실패: {error}")],
    }
}

fn restore(snapshots: &[Snapshot]) -> Result<(), String> {
    let mut failures = Vec::new();
    for snapshot in snapshots {
        let result = match &snapshot.contents {
            Some(bytes) => (|| {
                if fs::symlink_metadata(&snapshot.path).is_ok_and(|m| !m.is_file()) {
                    return Err(io::Error::other("Refusing to restore through non-file"));
                }
                let mut file = fs::File::create(&snapshot.path)?;
                file.write_all(bytes)?;
                file.sync_all()
            })(),
            None => match fs::remove_file(&snapshot.path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            },
        };
        if let Err(e) = result {
            failures.push(format!("{}: {e}", snapshot.path.display()));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("복원 실패: {}", failures.join("; ")))
    }
}

/// Explicit recovery. Preserve current files before restoring originals; retain both
/// records if restoration fails. Only use a trusted journal produced by this app.
pub fn recover(journal: &Path) -> Result<(), String> {
    let mut lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(journal)
        .map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|e| format!("{}: {e}", journal.display()))?;
    let mut bytes = Vec::new();
    lock.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let snapshots: Vec<Snapshot> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let paths = snapshots.iter().map(|s| s.path.clone()).collect::<Vec<_>>();
    let current = capture(&paths)?;
    let saved = journal.with_extension("before-recovery.json");
    let saved = if saved.exists() {
        journal.with_extension(format!("{}.before-recovery.json", Uuid::new_v4()))
    } else {
        saved
    };
    let _saved_file = persist(&saved, &current)?;
    restore(&snapshots)?;
    drop(lock);
    fs::remove_file(journal).map_err(|e| e.to_string())
}

/// Persist every original before mutation. An interrupted operation leaves a
/// journal beside the first protected file and blocks another transaction there.
pub fn run<T>(
    paths: &[PathBuf],
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let snapshots = capture(paths)?;
    let Some(first) = snapshots.first() else {
        return operation();
    };
    let journal = first
        .path
        .parent()
        .ok_or("Invalid transaction root")?
        .join(".deppilot-update-recovery.json");
    let lock = persist(&journal, &snapshots)?;
    let registration = registry()?.join(format!("{}.json", Uuid::new_v4()));
    let mut record = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&registration)
        .map_err(|e| e.to_string())?;
    record
        .write_all(&serde_json::to_vec(&journal).map_err(|e| e.to_string())?)
        .and_then(|()| record.sync_all())
        .map_err(|e| e.to_string())?;
    drop(record);
    match operation() {
        Ok(value) => {
            drop(lock);
            fs::remove_file(&journal)
                .map_err(|e| format!("업데이트 완료, 복구 기록 삭제 실패: {e}"))?;
            fs::remove_file(registration).map_err(|e| e.to_string())?;
            Ok(value)
        }
        Err(error) => match restore(&snapshots) {
            Ok(()) => {
                drop(lock);
                fs::remove_file(&journal).map_err(|e| e.to_string())?;
                fs::remove_file(registration).map_err(|e| e.to_string())?;
                Err(format!(
                    "{error} · manifest/lock 파일을 업데이트 전 상태로 복원했습니다"
                ))
            }
            Err(rollback) => Err(format!(
                "{error} · {rollback} · 백업: {}",
                journal.display()
            )),
        },
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use std::slice;

    #[test]
    fn startup_recovers_registered_journal_and_is_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let registry = directory.path().join("registry");
        fs::create_dir(&registry).unwrap();
        let target = directory.path().join("Cargo.toml");
        fs::write(&target, "original").unwrap();
        let snapshots = capture(slice::from_ref(&target)).unwrap();
        let journal = directory.path().join("journal.json");
        drop(persist(&journal, &snapshots).unwrap());
        fs::write(
            registry.join("entry.json"),
            serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        fs::write(&target, "interrupted").unwrap();
        let report = recover_registered(Ok(registry.clone()));
        assert_eq!(report, vec!["중단된 업데이트를 자동 복구했습니다"]);
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert!(recover_registered(Ok(registry)).is_empty());
    }

    #[test]
    fn active_transaction_cannot_be_recovered() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("Cargo.toml");
        fs::write(&target, "original").unwrap();
        let snapshots = capture(slice::from_ref(&target)).unwrap();
        let journal = directory.path().join("journal.json");
        let lock = persist(&journal, &snapshots).unwrap();
        fs::write(&target, "updating").unwrap();
        assert!(recover(&journal).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "updating");
        drop(lock);
        recover(&journal).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
    }
}
