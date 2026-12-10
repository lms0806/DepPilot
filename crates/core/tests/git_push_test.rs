use deppilot_core::{git, process::hidden_command};
use std::{fs, path::Path};

fn run(path: &Path, args: &[&str]) -> String {
    let output = hidden_command("git")
        .current_dir(path)
        .args(args)
        .output()
        .expect("Git fixture command should start");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn pushes_current_branch_to_local_remote_and_sets_upstream() {
    let directory = tempfile::tempdir().unwrap();
    let repo = directory.path().join("repo");
    let remote = directory.path().join("remote.git");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&remote).unwrap();
    run(&repo, &["init", "--initial-branch=main"]);
    run(&remote, &["init", "--bare"]);
    run(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fs::write(repo.join("file.txt"), "first").unwrap();
    run(&repo, &["add", "file.txt"]);
    run(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "initial",
        ],
    );
    git::push(&repo).unwrap();
    assert_eq!(
        run(&repo, &["rev-parse", "HEAD"]),
        run(&remote, &["rev-parse", "refs/heads/main"])
    );
    assert_eq!(
        run(&repo, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/main"
    );
    git::push(&repo).unwrap();
    run(&repo, &["checkout", "--detach"]);
    assert!(
        git::push(&repo).is_err(),
        "Detached HEAD must not be pushed"
    );
}

#[test]
fn rejects_push_without_remote() {
    let directory = tempfile::tempdir().unwrap();
    run(directory.path(), &["init", "--initial-branch=main"]);
    assert!(
        git::push(directory.path()).is_err(),
        "A missing remote must be reported"
    );
}
