use deppilot_integrations::cargo_paths::query;

const LOCK: &str = r#"
version = 4
[[package]]
name = "app"
version = "1.0.0"
dependencies = ["serde_with", "image", "legacy"]
[[package]]
name = "serde_with"
version = "3.25.0"
dependencies = ["chrono 0.4.45"]
[[package]]
name = "chrono"
version = "0.4.45"
[[package]]
name = "chrono"
version = "0.4.40"
[[package]]
name = "legacy"
version = "1.0.0"
dependencies = ["chrono 0.4.40"]
[[package]]
name = "image"
version = "0.25.0"
dependencies = ["rav1e"]
[[package]]
name = "rav1e"
version = "0.8.0"
dependencies = ["paste"]
[[package]]
name = "paste"
version = "1.0.15"
"#;

#[test]
fn shows_inactive_lock_dependencies_with_exact_versions_and_explanation() {
    let chrono = query(LOCK, "chrono", "0.4.45").unwrap();
    for text in [
        "chrono@0.4.45",
        "serde_with@3.25.0",
        "app@1.0.0",
        "optional and platform-specific",
        "does not confirm",
    ] {
        assert!(
            chrono.contains(text),
            "Expected {text} in lock-derived paths"
        );
    }
    assert!(
        !chrono.contains("legacy@"),
        "A different installed version must not leak into the path"
    );
    let paste = query(LOCK, "paste", "1.0.15").unwrap();
    for text in ["paste@1.0.15", "rav1e@0.8.0", "image@0.25.0", "app@1.0.0"] {
        assert!(paste.contains(text), "Expected reverse dependency {text}");
    }
    assert!(
        query(LOCK, "chrono", "0.4.40, 0.4.45")
            .unwrap()
            .contains("legacy@1.0.0"),
        "Multiple audit versions must be supported"
    );
    assert!(
        query(LOCK, "paste", "9.0.0").is_err(),
        "Absent versions must fail instead of showing a wrong dependency"
    );
}
#[test]
fn disambiguates_equal_versions_from_different_sources() {
    let lock = r#"
[[package]]
name = "app"
version = "1.0.0"
dependencies = ["demo 1.0.0 (registry+one)"]
[[package]]
name = "demo"
version = "1.0.0"
source = "registry+one"
[[package]]
name = "demo"
version = "1.0.0"
source = "git+two"
"#;
    let paths = query(lock, "demo", "1.0.0").unwrap();
    assert!(
        paths.contains("demo@1.0.0 (registry+one)"),
        "Source-qualified lock reference must resolve"
    );
    assert_eq!(paths.matches("app@1.0.0").count(), 1);
    assert!(
        query(
            &lock.replace("demo 1.0.0 (registry+one)", "demo"),
            "demo",
            "1.0.0"
        )
        .is_err(),
        "Ambiguous edges must not be guessed"
    );
}
#[test]
fn stops_cycles_and_rejects_invalid_locks() {
    let lock = r#"
[[package]]
name = "a"
version = "1.0.0"
dependencies = ["b"]
[[package]]
name = "b"
version = "1.0.0"
dependencies = ["a"]
"#;
    assert!(
        query(lock, "a", "1.0.0").unwrap().contains("(cycle)"),
        "Cycles must terminate with a marker"
    );
    assert!(
        query("not TOML", "demo", "1.0.0").is_err(),
        "Invalid lockfiles must produce an error"
    );
}
