use deppilot_core::{Dependency, DependencyKind, Ecosystem};
use deppilot_integrations::npm::apply_pnpm_lock_versions;
use std::fs;

#[test]
fn reads_direct_versions_from_pnpm_v9_lockfile() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pnpm-lock.yaml");
    fs::write(&path, "---\nlockfileVersion: '9.0'\nimporters:\n  .:\n    configDependencies: {}\n---\nlockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      react:\n        specifier: ^19.0.0\n        version: 19.3.1(@types/react@19.3.0)\n").unwrap();
    let mut dependencies = vec![Dependency {
        name: "react".into(),
        ecosystem: Ecosystem::Npm,
        requirement: "^19.0.0".into(),
        current_version: None,
        kind: DependencyKind::Direct,
    }];

    apply_pnpm_lock_versions(&path, &mut dependencies).unwrap();

    assert_eq!(dependencies[0].current_version.as_deref(), Some("19.3.1"));
}
