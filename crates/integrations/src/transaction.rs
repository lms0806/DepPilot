//! File-scoped transactions. Build artifacts and script side effects are not reverted.
use std::{fs, io, path::PathBuf};

/// Snapshot every target before running the operation; restore all targets on failure.
/// Missing targets are removed on rollback. Rollback errors are never hidden.
pub fn run<T>(
    paths: &[PathBuf],
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let snapshots = paths
        .iter()
        .map(|path| {
            let contents = match fs::read(path) {
                Ok(contents) => Some(contents),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(format!("{} 백업 실패: {error}", path.display())),
            };
            Ok((path, contents))
        })
        .collect::<Result<Vec<_>, String>>()?;
    match operation() {
        Ok(value) => Ok(value),
        Err(error) => {
            let mut failures = Vec::new();
            for (path, contents) in snapshots {
                let restored = match contents {
                    Some(contents) => fs::write(path, contents),
                    None => match fs::remove_file(path) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                        result => result,
                    },
                };
                if let Err(error) = restored {
                    failures.push(format!("{}: {error}", path.display()));
                }
            }
            if failures.is_empty() {
                Err(format!(
                    "{error} · manifest/lock 파일을 업데이트 전 상태로 복원했습니다"
                ))
            } else {
                Err(format!("{error} · 복원 실패: {}", failures.join("; ")))
            }
        }
    }
}
