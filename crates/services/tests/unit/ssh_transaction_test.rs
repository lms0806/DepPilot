use super::*;
use crate::sftp::tests::{client, handle, status, written_chunks};

#[test]
fn rollback_restores_exact_binary_and_text_bytes_and_removes_new_lock() {
    let backup = tempfile::tempdir().unwrap().keep();
    fs::write(backup.join("recovery"), b"backup").unwrap();
    let mut transaction = Transaction {
        files: BTreeMap::from([
            (
                "/app/Cargo.toml".into(),
                Some(b"\xef\xbb\xbfhello\r\n".to_vec()),
            ),
            ("/app/bun.lockb".into(), Some(b"\0\xffbinary".to_vec())),
            ("/app/package-lock.json".into(), None),
        ]),
        backup: Some(backup.clone()),
    };
    let (mut remote, requests) = client(vec![
        handle(1),
        status(2, 0),
        status(3, 0),
        handle(4),
        status(5, 0),
        status(6, 0),
        status(7, 0),
    ]);
    transaction.rollback(&mut remote).unwrap();
    assert_eq!(
        written_chunks(requests.lock().unwrap().clone()),
        vec![b"\xef\xbb\xbfhello\r\n".to_vec(), b"\0\xffbinary".to_vec()]
    );
    assert!(
        !backup.exists(),
        "Successful rollback should remove recovery copies"
    );
}
#[test]
fn failed_rollback_retains_recovery_files_and_reports_their_location() {
    let backup = tempfile::tempdir().unwrap().keep();
    fs::write(backup.join("0"), b"original").unwrap();
    let mut transaction = Transaction {
        files: BTreeMap::from([("/app/Cargo.toml".into(), Some(b"original".to_vec()))]),
        backup: Some(backup.clone()),
    };
    let (mut remote, _) = client(vec![status(1, 3)]);
    let error = transaction.rollback(&mut remote).unwrap_err();
    assert!(
        error.contains(&backup.display().to_string()),
        "Error must identify retained backups"
    );
    assert_eq!(fs::read(backup.join("0")).unwrap(), b"original");
    fs::remove_dir_all(backup).unwrap();
}
