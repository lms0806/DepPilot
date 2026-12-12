use deppilot_core::git::{
    diff_file, parse_changed_files, stage_all, stage_file, unstage_all, unstage_file,
    working_changes,
};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("Git must start");
    assert!(
        output.status.success(),
        "Git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn lists_all_nested_files_and_preserves_unicode_paths_with_git_quoting_enabled() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init"]);
    git(root, &["config", "core.quotePath", "true"]);
    fs::write(root.join("한글 수정 파일.txt"), "first\n").unwrap();
    fs::write(root.join(".gitignore"), "*.ignored\n").unwrap();
    git(root, &["add", "--", "한글 수정 파일.txt", ".gitignore"]);
    fs::write(root.join("한글 수정 파일.txt"), "first\nmodified\n").unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    let mut expected = BTreeSet::from(["한글 수정 파일.txt".to_owned()]);
    for number in 0..137 {
        let name = format!("nested/새 파일 {number}.txt");
        fs::write(root.join(&name), "new\n").unwrap();
        expected.insert(name);
    }
    fs::write(root.join("hidden.ignored"), "ignored\n").unwrap();
    let (unstaged, staged) = working_changes(&root.join("nested")).unwrap();
    assert_eq!(
        unstaged
            .into_iter()
            .map(|file| file.path)
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(
        staged
            .into_iter()
            .map(|file| file.path)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([".gitignore".into(), "한글 수정 파일.txt".into()])
    );
    assert!(
        diff_file(root, "한글 수정 파일.txt", false)
            .unwrap()
            .contains("+modified"),
        "Literal Unicode paths must remain usable for diff"
    );
    assert!(
        diff_file(root, "nested/새 파일 136.txt", false)
            .unwrap()
            .contains("+new"),
        "Every nested untracked file must be selectable"
    );
}

#[test]
fn nul_status_keeps_literal_arrow_quotes_newlines_and_partial_staging() {
    let bytes = b"R  new -> name\0old name\0MM a\"b.txt\0?? line\nname\0";
    let unstaged = parse_changed_files(bytes, false).unwrap();
    assert_eq!(
        unstaged.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        vec!["a\"b.txt", "line\nname"]
    );
    let staged = parse_changed_files(bytes, true).unwrap();
    assert_eq!(
        staged.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        vec!["new -> name", "a\"b.txt"]
    );
    for invalid in [b"R  name\0".as_slice(), b" M \0", b" M path\0\0"] {
        assert!(
            parse_changed_files(invalid, false).is_err(),
            "Malformed status must fail explicitly"
        );
    }
}

#[test]
fn selecting_a_bracketed_filename_does_not_match_other_paths() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init"]);
    fs::write(root.join("note[1].txt"), "selected content\n").unwrap();
    fs::write(root.join("note1.txt"), "other content\n").unwrap();
    stage_file(root, "note[1].txt").unwrap();
    let (_, staged) = working_changes(root).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged.first().unwrap().path, "note[1].txt");
    stage_file(root, "note1.txt").unwrap();
    let diff = diff_file(root, "note[1].txt", true).unwrap();
    assert!(
        diff.contains("+selected content"),
        "Selected file diff must be present"
    );
    assert!(
        !diff.contains("+other content"),
        "Git pathspec syntax must not select another file"
    );
    unstage_file(root, "note[1].txt").unwrap();
    let (_, staged) = working_changes(root).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged.first().unwrap().path, "note1.txt");
}

#[test]
fn stage_all_from_nested_project_includes_modifications_deletions_and_new_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init"]);
    git(root, &["config", "user.name", "DepPilot Test"]);
    git(root, &["config", "user.email", "deppilot@example.invalid"]);
    fs::write(root.join("partial.txt"), "original\n").unwrap();
    fs::write(root.join("deleted.txt"), "original\n").unwrap();
    fs::write(root.join(".gitignore"), "*.ignored\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "initial"]);
    fs::write(root.join("partial.txt"), "staged\n").unwrap();
    stage_file(root, "partial.txt").unwrap();
    fs::write(root.join("partial.txt"), "all changes\n").unwrap();
    fs::remove_file(root.join("deleted.txt")).unwrap();
    fs::write(root.join("new[1].txt"), "new\n").unwrap();
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("한글.txt"), "new\n").unwrap();
    fs::write(root.join("hidden.ignored"), "ignored\n").unwrap();
    stage_all(&nested).unwrap();
    let (unstaged, staged) = working_changes(root).unwrap();
    assert!(
        unstaged.is_empty(),
        "Every unstaged change should be staged"
    );
    assert_eq!(
        staged
            .into_iter()
            .map(|file| file.path)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "partial.txt".into(),
            "deleted.txt".into(),
            "new[1].txt".into(),
            "nested/한글.txt".into()
        ])
    );
    assert!(
        diff_file(root, "partial.txt", true)
            .unwrap()
            .contains("+all changes"),
        "Stage all must include the remaining portion of partially staged files"
    );
}

#[test]
fn unstage_all_without_a_commit_keeps_all_new_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init"]);
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("한글.txt"), "staged\n").unwrap();
    fs::write(root.join("nested/new.txt"), "new\n").unwrap();
    stage_all(root).unwrap();
    fs::write(root.join("한글.txt"), "unstaged edits\n").unwrap();
    unstage_all(&root.join("nested")).unwrap();
    let (unstaged, staged) = working_changes(root).unwrap();
    assert!(
        staged.is_empty(),
        "All additions must be removed from the index even before the first commit"
    );
    assert_eq!(unstaged.len(), 2);
    assert_eq!(
        fs::read_to_string(root.join("한글.txt")).unwrap(),
        "unstaged edits\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("nested/new.txt")).unwrap(),
        "new\n"
    );
}

#[test]
fn unstage_all_preserves_worktree_changes_and_head() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init"]);
    git(root, &["config", "user.name", "DepPilot Test"]);
    git(root, &["config", "user.email", "deppilot@example.invalid"]);
    for name in ["modified.txt", "deleted.txt"] {
        fs::write(root.join(name), "original\n").unwrap();
    }
    stage_all(root).unwrap();
    git(root, &["commit", "-m", "initial"]);
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .unwrap()
        .stdout;
    fs::write(root.join("modified.txt"), "staged\n").unwrap();
    fs::remove_file(root.join("deleted.txt")).unwrap();
    fs::write(root.join("new.txt"), "new\n").unwrap();
    stage_all(root).unwrap();
    fs::write(root.join("modified.txt"), "worktree\n").unwrap();
    unstage_all(root).unwrap();
    let (unstaged, staged) = working_changes(root).unwrap();
    assert!(staged.is_empty(), "All staged entries must be cleared");
    assert_eq!(unstaged.len(), 3);
    assert_eq!(
        fs::read_to_string(root.join("modified.txt")).unwrap(),
        "worktree\n"
    );
    assert!(
        !root.join("deleted.txt").exists(),
        "Unstaging must not restore a deleted file"
    );
    assert_eq!(fs::read_to_string(root.join("new.txt")).unwrap(), "new\n");
    assert_eq!(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(root)
            .output()
            .unwrap()
            .stdout,
        head
    );
}

#[test]
fn commit_history_stays_unavailable_until_the_first_commit() {
    use deppilot_core::git::status;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init"]);
    assert!(
        !status(root).unwrap().has_commits,
        "A newly initialized repository has no commits"
    );
    fs::write(root.join("new.txt"), "first\n").unwrap();
    stage_all(root).unwrap();
    assert!(
        !status(root).unwrap().has_commits,
        "Staging changes must not enable Push"
    );
    git(root, &["config", "user.name", "DepPilot Test"]);
    git(root, &["config", "user.email", "deppilot@example.invalid"]);
    git(root, &["commit", "-m", "initial"]);
    assert!(
        status(root).unwrap().has_commits,
        "The first commit must enable history availability"
    );
    fs::write(root.join("new.txt"), "modified\n").unwrap();
    assert!(
        status(root).unwrap().has_commits,
        "Unstaged edits must not hide existing commit history"
    );
    git(root, &["checkout", "--orphan", "empty-branch"]);
    assert!(
        !status(root).unwrap().has_commits,
        "History on another branch must not enable Push on an unborn branch"
    );
}
