use deppilot_core::DependencyKind;
use deppilot_core::{Dependency, Ecosystem};
use deppilot_integrations::cargo::{
    CargoLockVersions, apply_lock_versions, parse_manifest, parse_workspace,
};
use std::fs;

#[test]
fn includes_build_dependencies() {
    let directory = tempfile::tempdir().unwrap();
    let manifest = directory.path().join("Cargo.toml");
    fs::write(
        &manifest,
        "[package]\nname='demo'\nversion='0.1.0'\n[build-dependencies]\ntauri-build='2.8.0'\n",
    )
    .unwrap();

    let dependencies = parse_manifest(&manifest).unwrap();

    assert_eq!(dependencies.len(), 1);
    assert_eq!(dependencies[0].name, "tauri-build");
    assert_eq!(dependencies[0].requirement, "2.8.0");
    assert_eq!(dependencies[0].kind, DependencyKind::Build);
}

#[test]
fn reads_workspace_root_and_internal_crates() {
    let directory = tempfile::tempdir().unwrap();
    let member = directory.path().join("core");
    fs::create_dir(&member).unwrap();
    fs::create_dir(directory.path().join("src")).unwrap();
    fs::create_dir(member.join("src")).unwrap();
    fs::write(directory.path().join("src/lib.rs"), "").unwrap();
    fs::write(member.join("src/lib.rs"), "").unwrap();
    fs::write(
        directory.path().join("Cargo.toml"),
        "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[workspace]\nmembers=['core']\n[dependencies]\nserde='1'\napp-core={path='core'}\n",
    )
    .unwrap();
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname='app-core'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nthiserror='2'\n",
    )
    .unwrap();

    let crates = parse_workspace(directory.path()).unwrap();

    assert_eq!(crates.len(), 2);
    assert_eq!(crates[0].name, "app");
    assert_eq!(crates[0].dependencies[0].name, "serde");
    assert_eq!(crates[1].name, "app-core");
    assert_eq!(crates[1].dependencies[0].name, "thiserror");
}

#[test]
fn reads_workspace_dependencies_once_and_skips_inherited_member_entries() {
    let directory = tempfile::tempdir().unwrap();
    let member = directory.path().join("core");
    fs::create_dir(&member).unwrap();
    fs::create_dir(member.join("src")).unwrap();
    fs::write(member.join("src/lib.rs"), "").unwrap();
    fs::write(
        directory.path().join("Cargo.toml"),
        "[workspace]\nmembers=['core']\nresolver='2'\n[workspace.dependencies]\nserde='1.0.229'\n",
    )
    .unwrap();
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname='app-core'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nserde.workspace=true\nthiserror='2'\n",
    )
    .unwrap();

    let crates = parse_workspace(directory.path()).unwrap();
    let workspace = crates.iter().find(|item| item.is_workspace).unwrap();
    let member = crates.iter().find(|item| item.name == "app-core").unwrap();

    assert_eq!(workspace.dependencies.len(), 1);
    assert_eq!(workspace.dependencies[0].name, "serde");
    assert_eq!(workspace.dependencies[0].requirement, "1.0.229");
    assert_eq!(member.dependencies.len(), 1);
    assert_eq!(member.dependencies[0].name, "thiserror");
}

#[test]
fn lock_version_must_match_manifest_requirement() {
    let directory = tempfile::tempdir().unwrap();
    let lockfile = directory.path().join("Cargo.lock");
    fs::write(
        &lockfile,
        "[[package]]\nname='thiserror'\nversion='1.0.69'\n\n[[package]]\nname='thiserror'\nversion='2.0.21'\n",
    )
    .unwrap();
    let mut dependencies = vec![Dependency {
        name: "thiserror".into(),
        ecosystem: Ecosystem::Cargo,
        requirement: "2.0.21".into(),
        current_version: None,
        kind: DependencyKind::Direct,
    }];

    apply_lock_versions(&lockfile, &mut dependencies).unwrap();

    assert_eq!(dependencies[0].current_version.as_deref(), Some("2.0.21"));
}

#[test]
fn lock_snapshot_is_reusable_without_rereading_and_preserves_version_matching() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Cargo.lock");
    fs::write(
        &path,
        "[[package]]\nname='demo'\nversion='1.9.0'\n\n[[package]]\nname='demo'\nversion='1.10.0'\n\n[[package]]\nname='demo'\nversion='2.0.0'\n\n[[package]]\nname='demo'\nversion='invalid'\n",
    ).unwrap();
    let versions = CargoLockVersions::read(&path).unwrap();
    // A scan uses its original snapshot even if the file changes or disappears.
    fs::remove_file(&path).unwrap();
    for (requirement, expected) in [
        ("1", Some("1.10.0")),
        ("2", Some("2.0.0")),
        ("3", None),
        ("not a requirement", Some("2.0.0")),
    ] {
        let mut dependencies = vec![Dependency {
            name: "demo".into(),
            ecosystem: Ecosystem::Cargo,
            requirement: requirement.into(),
            current_version: Some("stale".into()),
            kind: DependencyKind::Direct,
        }];
        versions.apply(&mut dependencies);
        assert_eq!(dependencies[0].current_version.as_deref(), expected);
        dependencies[0].name = "missing".into();
        versions.apply(&mut dependencies);
        assert!(dependencies[0].current_version.is_none());
    }
}
