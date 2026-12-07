use deppilot_core::DependencyKind;
use deppilot_integrations::npm::{update_manifest, update_requirement};
use serde_json::{Value, json};
use std::fs;

#[test]
fn preserves_caret_tilde_and_exact_versions() {
    for (original, expected) in [
        ("^1.2.0", "^2.3.4"),
        ("~1.2.0", "~2.3.4"),
        ("1.2.0", "2.3.4"),
    ] {
        assert_eq!(update_requirement(original, "2.3.4").unwrap(), expected);
    }
    assert_eq!(
        update_requirement("~1.0.0-beta.1", "2.0.0-rc.1").unwrap(),
        "~2.0.0-rc.1"
    );
}

#[test]
fn rejects_special_requirements_and_invalid_target_versions() {
    for requirement in [
        "workspace:^",
        "file:../demo",
        "git+https://example.com/a.git",
        "npm:other@^1.0.0",
        ">=1 <2",
        "1.0.0 || 2.0.0",
        "*",
        "latest",
        "1.x",
        "~1.2",
        "",
        "=1.2.3",
    ] {
        assert!(
            update_requirement(requirement, "2.0.0").is_err(),
            "{requirement}"
        );
    }
    for version in ["latest", "^2.0.0", "2.0", "--flag"] {
        assert!(update_requirement("^1.0.0", version).is_err());
    }
}

#[test]
fn updates_current_manifest_sections_and_scoped_packages_independently() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("package.json");
    let original = json!({
        "name": "example", "scripts": {"test": "custom-test"},
        "dependencies": {"demo": "~1.0.0", "@scope/pkg": "1.2.3", "untouched": "^4.0.0"},
        "devDependencies": {"demo": "^1.0.0"}
    });
    fs::write(&path, original.to_string()).unwrap();
    update_manifest(
        &path,
        &[
            ("demo", DependencyKind::Direct, "2.0.0"),
            ("demo", DependencyKind::Development, "3.0.0"),
            ("@scope/pkg", DependencyKind::Direct, "2.4.0"),
        ],
    )
    .unwrap();
    let updated: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(updated["dependencies"]["demo"], "~2.0.0");
    assert_eq!(updated["devDependencies"]["demo"], "^3.0.0");
    assert_eq!(updated["dependencies"]["@scope/pkg"], "2.4.0");
    assert_eq!(
        updated["dependencies"]["untouched"],
        original["dependencies"]["untouched"]
    );
    assert_eq!(updated["scripts"], original["scripts"]);
    assert_eq!(updated["name"], original["name"]);
}

#[test]
fn invalid_or_missing_later_selection_does_not_write_partial_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("package.json");
    let original = r#"{"dependencies":{"good":"~1.0.0","special":"workspace:*"}}"#;
    for name in ["special", "missing"] {
        fs::write(&path, original).unwrap();
        assert!(
            update_manifest(
                &path,
                &[
                    ("good", DependencyKind::Direct, "2.0.0"),
                    (name, DependencyKind::Direct, "2.0.0")
                ]
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}
