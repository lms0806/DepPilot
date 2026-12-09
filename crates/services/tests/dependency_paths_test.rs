use deppilot_services::dependency_paths::extract_paths;
use serde_json::json;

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
