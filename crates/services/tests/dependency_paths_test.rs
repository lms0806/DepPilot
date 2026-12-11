use deppilot_services::dependency_paths::cargo_tree_or_lock;
use deppilot_services::dependency_paths::extract_paths;
use serde_json::json;

#[test]
fn cargo_empty_tree_and_command_failure_fall_back_to_the_lock_graph() {
    let lock = "[[package]]\nname='app'\nversion='1.0.0'\ndependencies=['paste']\n[[package]]\nname='paste'\nversion='1.0.15'\n";
    for tree in [Ok(String::new()), Err("cargo is not installed".into())] {
        let paths = cargo_tree_or_lock(tree, lock, "paste", "1.0.15").unwrap();
        assert!(
            paths.contains("paste@1.0.15") && paths.contains("app@1.0.0"),
            "Empty active trees must still show lockfile dependency paths"
        );
    }
    assert_eq!(
        cargo_tree_or_lock(Ok("active tree".into()), "invalid lock", "paste", "1.0.15").unwrap(),
        "active tree"
    );
    assert!(
        cargo_tree_or_lock(
            Err("cargo failed".into()),
            "invalid lock",
            "paste",
            "1.0.15"
        )
        .unwrap_err()
        .contains("cargo failed"),
        "If both fail, preserve the original command error"
    );
}

#[test]
fn yarn_classic_filters_version_sections_and_preserves_scoped_packages() {
    use deppilot_services::dependency_paths::classic_yarn_paths;
    let output = [
        json!({"type":"success","data":"Found \"@scope/demo@1.0.0\""}),
        json!({"type":"info","data":"Used by old-parent"}),
        json!({"type":"success","data":"Found \"parent#@scope/demo@2.0.0\""}),
        json!({"type":"info","data":"Used by new-parent"}),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let paths = classic_yarn_paths(&output, "@scope/demo", "2.0.0").unwrap();
    assert!(
        paths.contains("new-parent"),
        "Matching parent must be shown"
    );
    assert!(
        !paths.contains("old-parent"),
        "Other versions must not leak into the result"
    );
    assert!(
        classic_yarn_paths(&output, "@scope/demo", "9.0.0").is_err(),
        "Missing versions must fail"
    );
}

#[test]
fn finds_only_matching_version_in_multiple_parent_paths() {
    let tree = json!({"name":"app", "dependencies": {
        "parent-a": {"version":"1.0.0", "dependencies":{"vulnerable":{"version":"2.0.0"}}},
        "parent-b": {"version":"3.0.0", "dependencies":{"vulnerable":{"version":"2.0.0"}}},
        "vulnerable":{"version":"1.0.0"}
    }});
    assert_eq!(
        extract_paths(&tree, "vulnerable", "2.0.0"),
        [
            "app → parent-a@1.0.0 → vulnerable@2.0.0",
            "app → parent-b@3.0.0 → vulnerable@2.0.0"
        ]
    );
    assert!(
        extract_paths(&tree, "vulnerable", "9.0.0").is_empty(),
        "Unmatched versions must not produce paths"
    );
}

#[test]
fn supports_pnpm_workspace_and_development_dependencies() {
    let tree =
        json!([{"name":"frontend", "devDependencies":{"demo":{"version":"2.0.0(peer@1.0.0)"}}}]);
    assert_eq!(
        extract_paths(&tree, "demo", "2.0.0"),
        ["frontend → demo@2.0.0"]
    );
}
