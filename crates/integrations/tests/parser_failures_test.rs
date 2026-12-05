use deppilot_core::{Dependency, DependencyKind, Ecosystem};
use deppilot_integrations::{
    cargo::{self, CargoManifestError},
    npm::{self, NpmError},
};
use std::fs;

fn dependency(ecosystem: Ecosystem) -> Dependency {
    Dependency {
        name: "demo".into(),
        ecosystem,
        requirement: "^1.0.0".into(),
        kind: DependencyKind::Direct,
        current_version: Some("1.1.0".into()),
    }
}

#[test]
fn malformed_lockfiles_do_not_partially_mutate_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lock");
    fs::write(
        &path,
        r#"{"packages":{"node_modules/demo":{"version":"2.0.0"}},"broken": }"#,
    )
    .unwrap();
    let mut dependencies = vec![dependency(Ecosystem::Npm)];
    let original = dependencies.clone();
    assert!(matches!(
        npm::apply_lock_versions(&path, &mut dependencies),
        Err(NpmError::Json(_))
    ));
    assert_eq!(dependencies, original);
    fs::write(
        &path,
        "importers:\n  .:\n    dependencies:\n      demo:\n        version: [invalid\n",
    )
    .unwrap();
    assert!(matches!(
        npm::apply_pnpm_lock_versions(&path, &mut dependencies),
        Err(NpmError::Yaml(_))
    ));
    assert_eq!(dependencies, original);
    fs::write(
        &path,
        "[[package]]\nname = 'demo'\nversion = '2.0.0'\ninvalid = [",
    )
    .unwrap();
    let mut cargo_dependencies = vec![dependency(Ecosystem::Cargo)];
    let original_cargo = cargo_dependencies.clone();
    assert!(matches!(
        cargo::apply_lock_versions(&path, &mut cargo_dependencies),
        Err(CargoManifestError::Toml(_))
    ));
    assert_eq!(cargo_dependencies, original_cargo);
}

#[test]
fn invalid_manifest_field_types_and_syntax_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manifest");
    for text in [
        "{",
        r#"{"dependencies":{"demo":42}}"#,
        r#"{"dependencies":[]}"#,
    ] {
        fs::write(&path, text).unwrap();
        assert!(matches!(npm::parse_manifest(&path), Err(NpmError::Json(_))));
    }
    fs::write(&path, "[dependencies\ndemo = '1'").unwrap();
    assert!(matches!(
        cargo::parse_manifest(&path),
        Err(CargoManifestError::Toml(_))
    ));
}

#[test]
fn manifest_read_failures_are_not_reported_as_empty_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing");
    assert!(matches!(npm::parse_manifest(&path), Err(NpmError::Io(_))));
    assert!(matches!(
        cargo::parse_manifest(&path),
        Err(CargoManifestError::Io(_))
    ));
    fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(matches!(npm::parse_manifest(&path), Err(NpmError::Io(_))));
    assert!(matches!(
        cargo::parse_manifest(&path),
        Err(CargoManifestError::Io(_))
    ));
}

#[test]
fn lockfiles_without_package_or_matching_version_leave_installed_version_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Cargo.lock");
    fs::write(&path, "[[package]]\nname = 'demo'\nversion = 'not-semver'\n[[package]]\nname = 'demo'\nversion = '2.0.0'\n").unwrap();
    let mut dependencies = vec![dependency(Ecosystem::Cargo)];
    cargo::apply_lock_versions(&path, &mut dependencies).unwrap();
    assert_eq!(dependencies[0].current_version, None);
    fs::write(&path, r#"{"packages":{}}"#).unwrap();
    npm::apply_lock_versions(&path, &mut dependencies).unwrap();
    assert_eq!(dependencies[0].current_version, None);
}
