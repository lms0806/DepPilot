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
