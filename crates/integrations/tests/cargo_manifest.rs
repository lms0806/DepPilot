use deppilot_integrations::cargo::parse_manifest;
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
}
