use deppilot_core::git::{diff_file, discard_file, stage_file, working_changes};
use std::{fs, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .expect("Git must start");
    assert!(
        output.status.success(),
        "Git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn repository() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("Temporary repository");
    let root = directory.path();
    git(root, &["init"]);
    git(root, &["config", "user.name", "DepPilot Test"]);
    git(root, &["config", "user.email", "deppilot@example.invalid"]);
    for file in ["한글 파일.txt", "deleted.txt", "other.txt"] {
        fs::write(root.join(file), "original\n").expect("Initial file");
    }
    fs::write(root.join(".gitignore"), "*.ignored\n").expect("Ignore file");
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "initial"]);
    directory
}
#[test]
fn discard_keeps_staged_content_and_other_files_and_restores_deletion() {
    let repository = repository();
    let root = repository.path();
    fs::write(root.join("한글 파일.txt"), "staged\n").unwrap();
    stage_file(root, "한글 파일.txt").unwrap();
    fs::write(root.join("한글 파일.txt"), "unstaged\n").unwrap();
    fs::write(root.join("other.txt"), "keep other changes\n").unwrap();
    discard_file(root, "한글 파일.txt").unwrap();
    assert_eq!(
        fs::read_to_string(root.join("한글 파일.txt"))
            .unwrap()
            .trim(),
        "staged"
    );
    assert!(
        diff_file(root, "한글 파일.txt", true)
            .unwrap()
            .contains("+staged"),
        "Staged content must remain in the index"
    );
    assert_eq!(
        fs::read_to_string(root.join("other.txt")).unwrap(),
        "keep other changes\n"
    );
    fs::remove_file(root.join("deleted.txt")).unwrap();
    discard_file(root, "deleted.txt").unwrap();
    assert_eq!(
        fs::read_to_string(root.join("deleted.txt")).unwrap().trim(),
        "original"
    );
    assert!(
        discard_file(root, "한글 파일.txt").is_err(),
        "Staged-only changes must require unstaging before discard"
    );
}
#[test]
fn untracked_discard_deletes_only_the_selected_literal_file() {
    let repository = repository();
    let root = repository.path();
    for file in ["new[1].txt", "new1.txt", "hidden.ignored"] {
        fs::write(root.join(file), "keep unless selected\n").unwrap();
    }
    discard_file(root, "new[1].txt").unwrap();
    assert!(
        !root.join("new[1].txt").exists(),
        "Selected untracked file should be removed"
    );
    assert!(
        root.join("new1.txt").exists(),
        "Pathspec characters must not select another file"
    );
    assert!(
        discard_file(root, "hidden.ignored").is_err(),
        "Ignored files must not be discarded"
    );
    assert!(
        root.join("hidden.ignored").exists(),
        "Ignored file must remain intact"
    );
    let (unstaged, _) = working_changes(root).unwrap();
    assert!(
        unstaged.iter().any(|file| file.path == "new1.txt"),
        "Other changes must remain visible"
    );
}
#[test]
fn discard_rejects_outside_paths_and_directories_without_deleting_contents() {
    let directory = tempfile::tempdir().unwrap();
    let repository = repository();
    let root = repository.path();
    let outside = directory.path().join("outside.txt");
    fs::write(&outside, "preserved").unwrap();
    for path in ["", "../outside.txt", outside.to_str().unwrap()] {
        assert!(
            discard_file(root, path).is_err(),
            "Invalid discard target must fail: {path}"
        );
    }
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/new.txt"), "preserved").unwrap();
    assert!(
        discard_file(root, "nested").is_err(),
        "Directories cannot be discarded recursively"
    );
    assert_eq!(
        fs::read_to_string(root.join("nested/new.txt")).unwrap(),
        "preserved"
    );
    assert_eq!(fs::read_to_string(outside).unwrap(), "preserved");
}
