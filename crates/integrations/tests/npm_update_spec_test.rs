use deppilot_integrations::npm::update_spec;

#[test]
fn adds_caret_to_npm_update_versions() {
    assert_eq!(update_spec("react", "19.2.0"), "react@^19.2.0");
    assert_eq!(
        update_spec("@tauri-apps/plugin-dialog", "2.9.0"),
        "@tauri-apps/plugin-dialog@^2.9.0"
    );
}
