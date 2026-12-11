use deppilot_core::{DependencyKind, Ecosystem};
use deppilot_services::{
    models::{ProjectUpgradePlan, SelectedUpdate},
    ssh_update::payload,
    update::UpdatePlanner,
};
use deppilot_storage::config::RegisteredProject;
use std::collections::BTreeMap;

fn plan() -> ProjectUpgradePlan {
    let project: RegisteredProject = serde_json::from_str(r#"{"id":"ssh","name":"app","path":"/srv/app","enabled":true,"ssh":{"host":"server","path":"/srv/app"}}"#).expect("SSH project fixture must be valid");
    UpdatePlanner::prepare(
        0,
        project,
        vec![SelectedUpdate {
            pin_version: true,
            current_version: Some("1.0.0".into()),
            name: "demo".into(),
            version: "2.0.0".into(),
            kind: DependencyKind::Direct,
            ecosystem: Ecosystem::Cargo,
            manifest_path: Some("/srv/app/Cargo.toml".into()),
            cargo_workspace: true,
        }],
    )
    .expect("Remote plans should not attempt local Git commands")
}

#[test]
fn builds_remote_workspace_edit_and_preserves_expected_manifest() {
    let plan = plan();
    let original = "[workspace.dependencies]\ndemo = '1.0.0'\n";
    let files = BTreeMap::from([("Cargo.toml".into(), original.into())]);
    let request = payload(&plan, &files).unwrap();
    let edit = request
        .get("edits")
        .unwrap()
        .get("/srv/app/Cargo.toml")
        .unwrap();
    assert_eq!(edit.get("before").unwrap(), original);
    assert!(
        edit.get("after")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("=2.0.0"),
        "Pinned workspace dependency must be exact"
    );
    assert_eq!(
        request
            .get("updates")
            .unwrap()
            .as_array()
            .unwrap()
            .first()
            .unwrap()
            .get("current")
            .unwrap(),
        "1.0.0"
    );
}

#[test]
fn rejects_targets_outside_remote_root_and_missing_manifests() {
    let mut plan = plan();
    let files = BTreeMap::new();
    assert!(
        payload(&plan, &files).is_err(),
        "Missing remote manifests must fail before mutation"
    );
    plan.updates.first_mut().unwrap().manifest_path = Some("/srv/other/Cargo.toml".into());
    assert!(
        payload(&plan, &files).is_err(),
        "Updates must not escape the selected remote root"
    );
}

#[test]
fn node_updates_preserve_prefixes_and_dependency_sections_in_one_manifest() {
    let mut plan = plan();
    let template = || SelectedUpdate {
        ecosystem: Ecosystem::Npm,
        cargo_workspace: false,
        manifest_path: Some("/srv/app/package.json".into()),
        pin_version: false,
        current_version: Some("1.0.0".into()),
        name: "demo".into(),
        version: "2.0.0".into(),
        kind: DependencyKind::Direct,
    };
    plan.updates = vec![
        SelectedUpdate {
            name: "demo".into(),
            ..template()
        },
        SelectedUpdate {
            name: "dev".into(),
            kind: DependencyKind::Development,
            ..template()
        },
        SelectedUpdate {
            name: "fixed".into(),
            ..template()
        },
    ];
    let original = r#"{"dependencies":{"demo":"^1.0.0","fixed":"1.0.0"},"devDependencies":{"dev":"~1.0.0"},"scripts":{"test":"echo ok"}}"#;
    let request = payload(
        &plan,
        &BTreeMap::from([("package.json".into(), original.into())]),
    )
    .unwrap();
    let after: serde_json::Value = serde_json::from_str(
        request
            .pointer("/edits/~1srv~1app~1package.json/after")
            .unwrap()
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(after.pointer("/dependencies/demo").unwrap(), "^2.0.0");
    assert_eq!(after.pointer("/dependencies/fixed").unwrap(), "2.0.0");
    assert_eq!(after.pointer("/devDependencies/dev").unwrap(), "~2.0.0");
    assert_eq!(after.pointer("/scripts/test").unwrap(), "echo ok");
}
#[test]
fn pinned_node_updates_are_exact_and_unsupported_requirements_fail_before_writes() {
    let mut plan = plan();
    let update = plan.updates.first_mut().unwrap();
    update.ecosystem = Ecosystem::Npm;
    update.cargo_workspace = false;
    update.manifest_path = Some("/srv/app/package.json".into());
    let files = BTreeMap::from([(
        "package.json".into(),
        r#"{"dependencies":{"demo":"^1.0.0"}}"#.into(),
    )]);
    let request = payload(&plan, &files).unwrap();
    let after: serde_json::Value = serde_json::from_str(
        request
            .pointer("/edits/~1srv~1app~1package.json/after")
            .unwrap()
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(after.pointer("/dependencies/demo").unwrap(), "2.0.0");
    let invalid = BTreeMap::from([(
        "package.json".into(),
        r#"{"dependencies":{"demo":"workspace:*"}}"#.into(),
    )]);
    assert!(
        payload(&plan, &invalid).is_err(),
        "Workspace dependency aliases cannot be overwritten as registry versions"
    );
}
