use deppilot_core::{PackageManager, detect_package_manager};
use std::fs;

#[test]
fn package_manager_field_takes_priority_when_lockfile_agrees_or_is_missing() {
    for (value, expected) in [
        ("npm@11.0.0", PackageManager::Npm),
        ("pnpm@10.6.0", PackageManager::Pnpm),
        ("yarn@4.7.0", PackageManager::Yarn),
        ("bun@1.2.0", PackageManager::Bun),
    ] {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("package.json"),
            format!(r#"{{"packageManager":"{value}"}}"#),
        )
        .unwrap();
        assert_eq!(
            detect_package_manager(directory.path()).unwrap(),
            Some(expected)
        );
    }
}

#[test]
fn detects_each_supported_lockfile() {
    for (lockfile, expected) in [
        ("package-lock.json", PackageManager::Npm),
        ("npm-shrinkwrap.json", PackageManager::Npm),
        ("pnpm-lock.yaml", PackageManager::Pnpm),
        ("yarn.lock", PackageManager::Yarn),
        ("bun.lock", PackageManager::Bun),
        ("bun.lockb", PackageManager::Bun),
    ] {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join(lockfile), "lock").unwrap();
        assert_eq!(
            detect_package_manager(directory.path()).unwrap(),
            Some(expected)
        );
    }
}

#[test]
fn rejects_conflicting_declaration_and_lockfiles() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join("package.json"),
        r#"{"packageManager":"yarn@4.7.0"}"#,
    )
    .unwrap();
    fs::write(directory.path().join("pnpm-lock.yaml"), "lock").unwrap();
    assert!(detect_package_manager(directory.path()).is_err());

    fs::write(directory.path().join("package.json"), "{}").unwrap();
    fs::write(directory.path().join("package-lock.json"), "lock").unwrap();
    assert!(detect_package_manager(directory.path()).is_err());
}

#[test]
fn workspace_members_inherit_pnpm_but_keep_their_own_explicit_manager() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let member = root.join("apps/api");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"packageManager":"pnpm@12.29.0"}"#,
    )
    .unwrap();
    fs::write(root.join("pnpm-workspace.yaml"), "packages: ['apps/*']\n").unwrap();
    fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
    fs::write(member.join("package.json"), "{}").unwrap();
    assert_eq!(
        detect_package_manager(&member).unwrap(),
        Some(PackageManager::Pnpm)
    );
    let cargo_folder = root.join("src-tauri");
    fs::create_dir(&cargo_folder).unwrap();
    assert_eq!(
        detect_package_manager(&cargo_folder).unwrap(),
        None,
        "A Rust-only directory must not inherit the Node package manager"
    );
    fs::write(member.join("package-lock.json"), "{}").unwrap();
    assert_eq!(
        detect_package_manager(&member).unwrap(),
        Some(PackageManager::Npm)
    );
    fs::remove_file(member.join("package-lock.json")).unwrap();
    let nested = member.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("package.json"), "{}").unwrap();
    assert_eq!(
        detect_package_manager(&nested).unwrap(),
        None,
        "An independent nested package must not inherit across its parent package boundary"
    );
}
