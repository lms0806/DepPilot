use deppilot_core::{git, process::hidden_command};
use std::{fs, slice};

#[test]
fn invalid_paths_are_rejected_before_staging_or_reading_outside_repository() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    assert!(
        hidden_command("git")
            .arg("init")
            .current_dir(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, "private outside content").unwrap();
    for path in [
        "",
        "../outside.txt",
        "nested/../../outside.txt",
        outside.to_str().unwrap(),
    ] {
        assert!(git::stage_file(&repo, path).is_err());
        assert!(git::unstage_file(&repo, path).is_err());
        assert!(git::diff_file(&repo, path, false).is_err());
    }
    assert!(git::paths_have_changes(&repo, slice::from_ref(&outside)).is_err());
    assert!(git::changed_files(&repo, true).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(outside).unwrap(),
        "private outside content"
    );
}

#[test]
fn empty_commit_and_no_staged_files_fail_without_creating_commit() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        hidden_command("git")
            .arg("init")
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(git::commit(dir.path(), "   ").is_err());
    fs::write(dir.path().join("untracked.txt"), "keep").unwrap();
    assert!(git::commit(dir.path(), "must not commit").is_err());
    assert!(
        !hidden_command("git")
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("untracked.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn non_repository_and_missing_diff_file_return_errors() {
    let dir = tempfile::tempdir().unwrap();
    assert!(git::status(dir.path()).is_err());
    assert!(git::changed_files(dir.path(), false).is_err());
    assert!(
        hidden_command("git")
            .arg("init")
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(git::diff_file(dir.path(), "missing.txt", false).is_err());
}
