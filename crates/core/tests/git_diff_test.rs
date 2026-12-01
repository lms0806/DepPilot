use deppilot_core::git::{changed_files, commit, diff_file, stage_file, unstage_file};
use std::{fs, process::Command};

#[test]
fn reads_staged_and_unstaged_diffs_separately() {
    let directory = tempfile::tempdir().unwrap();
    let init = Command::new("git")
        .arg("init")
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(init.status.success());

    let file = directory.path().join("example.txt");
    fs::write(&file, "first\n").unwrap();
    let add = Command::new("git")
        .args(["add", "--", "example.txt"])
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(add.status.success());

    fs::write(&file, "first\nsecond\n").unwrap();
    fs::write(directory.path().join("new.txt"), "new content\n").unwrap();
    let nested = directory.path().join("nested");
    fs::create_dir(&nested).unwrap();

    let staged_files = changed_files(&nested, true).unwrap();
    let unstaged_files = changed_files(&nested, false).unwrap();
    assert_eq!(staged_files[0].path, "example.txt");
    assert!(unstaged_files.iter().any(|file| file.path == "example.txt"));
    assert!(unstaged_files.iter().any(|file| file.path == "new.txt"));

    let staged = diff_file(&nested, "example.txt", true).unwrap();
    let unstaged = diff_file(&nested, "example.txt", false).unwrap();
    let untracked = diff_file(&nested, "new.txt", false).unwrap();
    assert!(staged.contains("+first"));
    assert!(unstaged.contains("+second"));
    assert!(untracked.contains("+new content"));

    unstage_file(&nested, "example.txt").unwrap();
    assert!(changed_files(&nested, true).unwrap().is_empty());

    stage_file(&nested, "new.txt").unwrap();
    assert!(
        changed_files(&nested, true)
            .unwrap()
            .iter()
            .any(|file| file.path == "new.txt")
    );

    for args in [
        ["config", "user.name", "DepPilot Test"],
        ["config", "user.email", "deppilot@example.invalid"],
    ] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(directory.path())
                .status()
                .unwrap()
                .success()
        );
    }
    let summary = commit(&nested, "test commit").unwrap();
    assert!(summary.contains("test commit"));
    assert!(changed_files(&nested, true).unwrap().is_empty());
}
