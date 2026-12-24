use deppilot_services::scan::project_dependencies;
use deppilot_storage::config::RegisteredProject;
use std::fs;

fn scan(lock_name: &str, source: &str) -> (Vec<Option<String>>, Vec<String>) {
    let dir = tempfile::tempdir().expect("temporary project");
    fs::write(
        dir.path().join("package.json"),
        r#"{
        "dependencies": {"demo":"^1.0.0", "@scope/pkg":"~2.0.0"},
        "devDependencies": {"dev":"^3.0.0"}
    }"#,
    )
    .expect("write manifest");
    fs::write(dir.path().join(lock_name), source).expect("write lockfile");
    if lock_name == "npm-shrinkwrap.json" {
        fs::write(
            dir.path().join("package-lock.json"),
            r#"{"packages":{"node_modules/demo":{"version":"9.9.9"}}}"#,
        )
        .expect("write stale package lock");
    }
    let project = RegisteredProject {
        ssh: None,
        id: "id".into(),
        name: "fixture".into(),
        path: dir.path().into(),
        enabled: true,
        detected_from: None,
    };
    let (rows, errors) = project_dependencies(0, &project);
    (
        rows.into_iter()
            .map(|row| row.dependency.current_version)
            .collect(),
        errors,
    )
}

fn expected() -> Vec<Option<String>> {
    ["2.0.9", "1.2.3", "3.1.0"]
        .into_iter()
        .map(|v| Some(v.into()))
        .collect()
}

#[test]
fn pnpm_workspace_members_use_their_shared_lock_importer_and_skip_internal_links() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let api = root.join("apps/api");
    fs::create_dir_all(&api).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"packageManager":"pnpm@12.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join("pnpm-workspace.yaml"), "packages: ['apps/*']\n").unwrap();
    fs::write(api.join("package.json"),r#"{"dependencies":{"demo":"^2.0.0","@workspace/shared":"workspace:*","local":"file:../../local"},"devDependencies":{"dev":"~3.0.0"}}"#).unwrap();
    fs::write(root.join("pnpm-lock.yaml"),"---\nimporters:\n  .:\n    packageManagerDependencies:\n      pnpm: {version: '12.0.0'}\n---\nimporters:\n  .:\n    dependencies:\n      demo: {version: '1.0.0'}\n  apps/api:\n    dependencies:\n      demo: {version: '2.1.0(peer@4.0.0)'}\n      '@workspace/shared': {version: 'link:../../packages/shared'}\n    devDependencies:\n      dev: {version: '3.0.5'}\n").unwrap();
    let project = RegisteredProject {
        ssh: None,
        id: "api".into(),
        name: "api".into(),
        path: api,
        enabled: true,
        detected_from: Some("workspace".into()),
    };
    let (rows, errors) = project_dependencies(0, &project);
    assert!(
        errors.is_empty(),
        "Shared lock must parse successfully: {errors:?}"
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .find(|r| r.dependency.name == "demo")
            .unwrap()
            .dependency
            .current_version
            .as_deref(),
        Some("2.1.0")
    );
    assert_eq!(
        rows.iter()
            .find(|r| r.dependency.name == "dev")
            .unwrap()
            .dependency
            .current_version
            .as_deref(),
        Some("3.0.5")
    );
}

#[test]
fn yarn_classic_matches_exact_grouped_selectors_and_scoped_dev_packages() {
    let (versions, errors) = scan(
        "yarn.lock",
        r#"# yarn lockfile v1
"demo@^1.0.0", "demo@~1.2.0":
  version "1.2.3"
  resolved "https://example.test/demo.tgz"
demo@^9.0.0:
  version "9.9.9"
"@scope/pkg@~2.0.0":
  version "2.0.9"
dev@^3.0.0:
  version "3.1.0"
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(versions, expected());
}

#[test]
fn yarn_berry_skips_metadata_and_matches_npm_protocol() {
    let (versions, errors) = scan(
        "yarn.lock",
        r#"__metadata:
  version: 8
  cacheKey: 10c0
"demo@npm:^1.0.0, demo@npm:~1.2.0":
  version: 1.2.3
  resolution: "demo@npm:1.2.3"
"@scope/pkg@npm:~2.0.0":
  version: 2.0.9
"dev@npm:^3.0.0":
  version: 3.1.0
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(versions, expected());
}

#[test]
fn bun_jsonc_reads_root_packages_without_using_nested_versions() {
    let (versions, errors) = scan(
        "bun.lock",
        r#"{
      // trailing commas and comment-like strings are valid
      "lockfileVersion": 1,
      "workspaces": {"": {"name": "fixture"}},
      "packages": {
        "demo": ["demo@1.2.3", "https://example.test/a/*x*/", {}, "sha"],
        "parent/demo": ["demo@9.9.9", "", {}, "sha"],
        "@scope/pkg": ["@scope/pkg@2.0.9", "", {}, "sha"],
        /* development dependency */
        "dev": ["dev@3.1.0", "", {}, "sha",],
      },
    }"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(versions, expected());
}

#[test]
fn malformed_lockfiles_preserve_rows_without_partial_versions() {
    for (name, source) in [
        ("yarn.lock", "demo@^1.0.0:\n  version \"1.2.3\"\nbroken"),
        (
            "yarn.lock",
            "__metadata:\n  version: 8\n\"demo@npm:^1.0.0\": [",
        ),
        (
            "bun.lock",
            "{\"lockfileVersion\":1,\"packages\": { /* unclosed",
        ),
        ("bun.lock", "{\"lockfileVersion\":99,\"packages\": {}}"),
    ] {
        let (versions, errors) = scan(name, source);
        assert_eq!(versions, vec![None, None, None]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains(name));
    }
}

#[test]
fn missing_selectors_and_non_registry_bun_packages_remain_unknown() {
    for (name, source) in [
        ("yarn.lock", "demo@^9.0.0:\n  version \"9.9.9\"\n"),
        (
            "bun.lock",
            r#"{"lockfileVersion":1,"packages":{
          "demo":["other@1.2.3"], "@scope/pkg":["@scope/pkg@workspace:packages/pkg"]
        }}"#,
        ),
    ] {
        let (versions, errors) = scan(name, source);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(versions, vec![None, None, None]);
    }
}

#[test]
fn binary_bun_lock_reports_actionable_error() {
    let (versions, errors) = scan("bun.lockb", "binary fixture");
    assert_eq!(versions, vec![None, None, None]);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("--save-text-lockfile"));
}

#[test]
fn npm_shrinkwrap_takes_precedence_over_package_lock() {
    let (versions, errors) = scan(
        "npm-shrinkwrap.json",
        r#"{"packages":{
        "node_modules/demo":{"version":"1.2.3"},
        "node_modules/@scope/pkg":{"version":"2.0.9"},
        "node_modules/dev":{"version":"3.1.0"}
    }}"#,
    );
    assert!(errors.is_empty());
    assert_eq!(versions, expected());
}
