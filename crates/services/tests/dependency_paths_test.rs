use deppilot_services::dependency_paths::extract_paths;
use serde_json::json;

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
