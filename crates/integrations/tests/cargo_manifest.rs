use deppilot_core::DependencyKind;
use deppilot_integrations::cargo::{parse_manifest, parse_workspace};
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
