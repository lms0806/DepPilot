use deppilot_services::ssh::{validate, write_snapshot};
use deppilot_storage::config::SshProject;
use std::{collections::BTreeMap, fs};

#[test]
fn shared_cargo_lock_resolves_each_member_and_preserves_rows_on_parse_failure() {
    use deppilot_services::ssh::parse_snapshot;
    use deppilot_storage::config::RegisteredProject;
    let project = RegisteredProject {
        ssh: Some(serde_json::from_str(r#"{"host":"server","path":"/srv/app"}"#).unwrap()),
        id: "remote".into(),
        name: "workspace".into(),
        path: "/srv/app".into(),
        enabled: true,
        detected_from: None,
    };
    let mut files = BTreeMap::from([
        ("Cargo.toml".into(), "[workspace]\nmembers=['a','b']\n".into()),
        ("a/Cargo.toml".into(), "[package]\nname='a'\nversion='0.1.0'\n[dependencies]\ndemo='1'\n".into()),
        ("b/Cargo.toml".into(), "[package]\nname='b'\nversion='0.1.0'\n[dependencies]\ndemo='2'\n".into()),
        ("Cargo.lock".into(), "version=4\n[[package]]\nname='demo'\nversion='1.10.0'\n[[package]]\nname='demo'\nversion='2.0.0'\n".into()),
    ]);
    let (rows, errors) = parse_snapshot(0, &project, &files).unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(rows.len(), 2);
    for (name, version) in [("a", "1.10.0"), ("b", "2.0.0")] {
        let row = rows
            .iter()
            .find(|row| row.crate_name.as_deref() == Some(name))
            .unwrap();
        assert_eq!(row.dependency.current_version.as_deref(), Some(version));
    }
    files.insert("Cargo.lock".into(), "[broken".into());
    let (rows, errors) = parse_snapshot(0, &project, &files).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.dependency.current_version.is_none())
    );
    assert_eq!(errors.len(), 2);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("workspace / a: Cargo.lock"))
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("workspace / b: Cargo.lock"))
    );
}

#[test]
fn scans_remote_cargo_workspace_without_source_files_or_local_cargo_metadata() {
    use deppilot_services::ssh::parse_snapshot;
    use deppilot_storage::config::RegisteredProject;
    let source: SshProject =
        serde_json::from_str(r#"{"host":"server","path":"/srv/app"}"#).unwrap();
    let project = RegisteredProject {
        ssh: Some(source),
        id: "remote".into(),
        name: "app".into(),
        path: "/srv/app".into(),
        enabled: true,
        detected_from: None,
    };
    let files = BTreeMap::from([
        ("Cargo.toml".into(), "[workspace]\nmembers=['crates/core']\n[workspace.dependencies]\nserde='1.0'\ncore={path='crates/core'}\n".into()),
        ("Cargo.lock".into(), "version=4\n[[package]]\nname='serde'\nversion='1.0.230'\n[[package]]\nname='thiserror'\nversion='2.0.21'\n".into()),
        ("crates/core/Cargo.toml".into(), "[package]\nname='core'\nversion='0.1.0'\n[dependencies]\nserde.workspace=true\nthiserror='2.0.21'\n".into()),
    ]);
    let (rows, errors) = parse_snapshot(0, &project, &files).unwrap();
    assert!(
        errors.is_empty(),
        "Manifest-only scan must not require Cargo sources: {errors:?}"
    );
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter().all(|row| row
            .manifest_path
            .as_ref()
            .is_some_and(|path| path.to_string_lossy().starts_with("/srv/app/"))),
        "Update targets must point to remote manifests"
    );
}

#[test]
fn registration_discovers_each_remote_subproject_before_registering() {
    use deppilot_services::ssh::discover_snapshot;
    let source = SshProject {
        root_group: None,
        session_name: "server".into(),
        host: "example".into(),
        port: 22,
        username: "deploy".into(),
        private_key: None,
        path: "/srv/melog".into(),
    };
    let files = BTreeMap::from([
        ("frontend/package.json".into(), "{}".into()),
        ("backend/package.json".into(), "{}".into()),
        (
            "internal/Cargo.toml".into(),
            "[package]\nname='internal'\nversion='0.1.0'".into(),
        ),
    ]);
    assert_eq!(
        discover_snapshot(&source, &files).unwrap(),
        ["/srv/melog/backend", "/srv/melog/frontend"]
    );
    assert_eq!(
        discover_snapshot(&source, &BTreeMap::new()).unwrap(),
        ["/srv/melog"]
    );
}

#[test]
fn parses_remote_folder_listing_and_rejects_invalid_entries() {
    use deppilot_services::ssh::parse_directory;
    let listing = parse_directory(
        br#"{"path":"/home/deploy","directories":["app","my project"],"files":["package.json"]}"#,
    )
    .unwrap();
    assert_eq!(listing.path, "/home/deploy");
    assert_eq!(listing.directories, ["app", "my project"]);
    assert_eq!(listing.files, ["package.json"]);
    assert!(
        parse_directory(br#"{"path":"relative","directories":[],"files":[]}"#).is_err(),
        "Returned paths must be absolute"
    );
    assert!(
        parse_directory(br#"{"path":"/home","directories":["../etc"],"files":[]}"#).is_err(),
        "Folder names must not contain traversal"
    );
}

#[test]
fn scans_remote_subproject_manifests_without_leaking_temporary_paths() {
    use deppilot_services::ssh::parse_snapshot;
    use deppilot_storage::config::RegisteredProject;
    let project = RegisteredProject {
        ssh: Some(SshProject {
            root_group: None,
            session_name: "Test".into(),
            port: 22,
            username: String::new(),
            private_key: None,
            host: "server".into(),
            path: "/srv/app".into(),
        }),
        id: "remote-id".into(),
        name: "server:app".into(),
        path: "/srv/app".into(),
        enabled: true,
        detected_from: None,
    };
    let files = BTreeMap::from([
        (
            "frontend/package.json".into(),
            r#"{"dependencies":{"demo":"^1.0.0"}}"#.into(),
        ),
        (
            "frontend/package-lock.json".into(),
            r#"{"lockfileVersion":3,"packages":{"node_modules/demo":{"version":"1.2.3"}}}"#.into(),
        ),
    ]);
    let (rows, errors) = parse_snapshot(7, &project, &files).unwrap();
    assert!(
        errors.is_empty(),
        "Valid remote snapshot should parse: {errors:?}"
    );
    let row = rows.first().unwrap();
    assert_eq!(row.project_id, "remote-id");
    assert_eq!(row.project_index, 7);
    assert_eq!(row.dependency.current_version.as_deref(), Some("1.2.3"));
    assert_eq!(
        row.manifest_path.as_ref().unwrap().to_string_lossy(),
        "/srv/app/frontend/package.json"
    );
}

#[test]
fn accepts_ssh_alias_and_absolute_folder_but_rejects_command_injection() {
    let mut source = SshProject {
        root_group: None,
        session_name: "Test".into(),
        port: 22,
        username: String::new(),
        private_key: None,
        host: "user@server".into(),
        path: "/srv/my project".into(),
    };
    assert!(
        validate(&source).is_ok(),
        "Valid SSH target should be accepted"
    );
    for host in ["-oProxyCommand=evil", "host;id", "host name", ""] {
        source.host = host.into();
        assert!(
            validate(&source).is_err(),
            "Invalid host must be rejected: {host}"
        );
    }
    source.host = "production-alias".into();
    source.path = "relative/path".into();
    assert!(validate(&source).is_err(), "Remote paths must be absolute");
}

#[test]
fn session_fields_roundtrip_and_legacy_connections_remain_readable() {
    let legacy: SshProject =
        serde_json::from_str(r#"{"host":"user@server","path":"/srv/app"}"#).unwrap();
    assert_eq!(legacy.port, 22);
    assert!(
        legacy.username.is_empty(),
        "Legacy user@host targets retain their user"
    );
    let directory = tempfile::tempdir().unwrap();
    let key = directory.path().join("private key");
    fs::write(&key, "test key fixture").unwrap();
    let source = SshProject {
        root_group: None,
        session_name: "Production".into(),
        host: "server".into(),
        port: 2222,
        username: "deploy".into(),
        private_key: Some(key.clone()),
        path: "/srv/app".into(),
    };
    assert!(
        validate(&source).is_ok(),
        "Explicit session fields should be valid"
    );
    let serialized = serde_json::to_string(&source).unwrap();
    assert!(
        !serialized.contains("test key fixture"),
        "Private-key contents must not be stored"
    );
    let restored: SshProject = serde_json::from_str(&serialized).unwrap();
    assert_eq!(restored.session_name, "Production");
    assert_eq!(restored.port, 2222);
    assert_eq!(restored.username, "deploy");
    assert_eq!(restored.private_key, Some(key));
    let mut invalid = source.clone();
    invalid.port = 0;
    assert!(validate(&invalid).is_err(), "Port zero must be rejected");
    invalid = source;
    invalid.private_key = Some(directory.path().join("missing-key"));
    assert!(validate(&invalid).is_err(), "Missing keys must be rejected");
}

#[test]
fn snapshot_only_writes_allowlisted_files_within_temporary_root() {
    let directory = tempfile::tempdir().unwrap();
    let files = BTreeMap::from([("frontend/package.json".into(), "{}".into())]);
    write_snapshot(directory.path(), &files).unwrap();
    assert_eq!(
        fs::read_to_string(directory.path().join("frontend/package.json")).unwrap(),
        "{}"
    );
    for path in [
        "../package.json",
        "/package.json",
        "nested/../../Cargo.toml",
        "nested/.env",
        "nested\\package.json",
    ] {
        let files = BTreeMap::from([(path.into(), "private".into())]);
        assert!(
            write_snapshot(directory.path(), &files).is_err(),
            "Unsafe snapshot path must be rejected: {path}"
        );
    }
}
