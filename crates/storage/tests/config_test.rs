use deppilot_storage::config::{AppConfig, ConfigError};
use std::{collections::HashSet, fs};

#[test]
fn defaults_auto_check_interval_to_ten_minutes() {
    let config: AppConfig = serde_json::from_str(
        r#"{
            "projects": [],
            "settings": {
                "auto_scan": true,
                "scan_interval_minutes": 60,
                "check_vulnerabilities": true,
                "check_updates": true
            }
        }"#,
    )
    .unwrap();

    assert_eq!(config.settings.scan_interval_seconds, 600);
    assert_eq!(config.settings.last_scan_unix_seconds, None);
}

#[test]
fn migrates_the_removed_ten_second_test_interval() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    fs::write(
        &path,
        r#"{
            "projects": [],
            "settings": {
                "auto_scan": true,
                "scan_interval_minutes": 0,
                "scan_interval_seconds": 10,
                "check_vulnerabilities": true,
                "check_updates": true
            }
        }"#,
    )
    .unwrap();

    let config = AppConfig::load(&path).unwrap();

    assert_eq!(config.settings.scan_interval_seconds, 600);
    assert_eq!(config.settings.scan_interval_minutes, 10);
}

#[test]
fn persists_auto_check_and_last_scan_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    let mut config = AppConfig::default();
    config.settings.auto_scan = false;
    config.settings.scan_interval_minutes = 30;
    config.settings.scan_interval_seconds = 1_800;
    config.settings.last_scan_unix_seconds = Some(1_796_086_800);

    config.save(&path).unwrap();
    let loaded = AppConfig::load(&path).unwrap();

    assert!(!loaded.settings.auto_scan);
    assert_eq!(loaded.settings.scan_interval_minutes, 30);
    assert_eq!(loaded.settings.scan_interval_seconds, 1_800);
    assert_eq!(loaded.settings.last_scan_unix_seconds, Some(1_796_086_800));
}

#[test]
fn loads_projects_saved_before_detection_source_was_added() {
    let config: AppConfig = serde_json::from_str(
        r#"{
            "projects": [{
                "name": "backend",
                "path": "C:/projects/backend",
                "enabled": true
            }]
        }"#,
    )
    .unwrap();

    assert_eq!(config.projects[0].detected_from, None);
}

#[test]
fn corrupt_config_returns_parse_error_without_overwriting_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    let corrupt = b"{\"projects\": [truncated";
    fs::write(&path, corrupt).unwrap();
    assert!(matches!(AppConfig::load(&path), Err(ConfigError::Json(_))));
    assert_eq!(fs::read(path).unwrap(), corrupt);
}

#[test]
fn unreadable_config_path_returns_io_error_instead_of_defaults() {
    let directory = tempfile::tempdir().unwrap();
    assert!(matches!(
        AppConfig::load(directory.path()),
        Err(ConfigError::Io(_))
    ));
}

#[test]
fn failed_temporary_write_preserves_previous_config() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    let mut config = AppConfig::default();
    config.save(&path).unwrap();
    let original = fs::read(&path).unwrap();
    // A directory at the temporary file path causes a deterministic write failure on every OS.
    fs::create_dir(path.with_extension("json.tmp")).unwrap();
    config.settings.auto_scan = false;
    assert!(matches!(config.save(&path), Err(ConfigError::Io(_))));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(AppConfig::load(&path).unwrap().settings.auto_scan);
}

#[test]
fn failed_rename_keeps_existing_target_and_recoverable_temporary_config() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("sentinel"), "keep").unwrap();
    let config = AppConfig::default();
    assert!(matches!(config.save(&path), Err(ConfigError::Io(_))));
    assert_eq!(fs::read_to_string(path.join("sentinel")).unwrap(), "keep");
    assert!(AppConfig::load(&path.with_extension("json.tmp")).is_ok());
}

#[test]
fn invalid_parent_directory_does_not_replace_existing_file() {
    let directory = tempfile::tempdir().unwrap();
    let parent = directory.path().join("parent");
    fs::write(&parent, "keep").unwrap();
    assert!(matches!(
        AppConfig::default().save(&parent.join("config.json")),
        Err(ConfigError::Io(_))
    ));
    assert_eq!(fs::read_to_string(parent).unwrap(), "keep");
}

#[test]
fn migrates_missing_blank_and_duplicate_ids_and_persists_them() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    fs::write(
        &path,
        r#"{"projects":[
        {"id":"existing-id","name":"backend","path":"a/backend","enabled":true},
        {"id":"existing-id","name":"backend","path":"b/backend","enabled":true},
        {"name":"backend","path":"c/backend","enabled":true},
        {"id":" ","name":"backend","path":"d/backend","enabled":true}
    ]}"#,
    )
    .unwrap();
    let config = AppConfig::load(&path).unwrap();
    assert_eq!(config.projects[0].id, "existing-id");
    let ids: HashSet<_> = config.projects.iter().map(|p| &p.id).collect();
    assert_eq!(ids.len(), 4);
    assert!(ids.iter().all(|id| !id.trim().is_empty()));
    let loaded = AppConfig::load(&path).unwrap();
    for (before, after) in config.projects.iter().zip(&loaded.projects) {
        assert_eq!(before.id, after.id);
    }
}

#[test]
fn project_identity_survives_rename_relocation_and_reordering() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    fs::write(
        &path,
        r#"{"projects":[
        {"name":"backend","path":"a/backend","enabled":true},
        {"name":"backend","path":"b/backend","enabled":true}
    ]}"#,
    )
    .unwrap();
    let mut config = AppConfig::load(&path).unwrap();
    let id = config.projects[0].id.clone();
    config.projects[0].name = "renamed".into();
    config.projects[0].path = "moved/backend".into();
    config.projects.reverse();
    config.save(&path).unwrap();
    let loaded = AppConfig::load(&path).unwrap();
    assert_eq!(loaded.projects[1].id, id);
    assert_eq!(loaded.projects[1].name, "renamed");
}
#[test]
fn persists_project_selection_and_defaults_legacy_selection() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    let mut config = AppConfig::default();
    config.selected_project_ids.insert("project-a".into());
    config.active_project_id = Some("project-a".into());
    config.save(&path).unwrap();
    let restored = AppConfig::load(&path).unwrap();
    assert_eq!(restored.selected_project_ids, config.selected_project_ids);
    assert_eq!(restored.active_project_id, config.active_project_id);
    fs::write(&path, "{}").unwrap();
    let legacy = AppConfig::load(&path).unwrap();
    assert!(
        legacy.selected_project_ids.is_empty(),
        "기존 설정은 선택 없이 시작해야 합니다"
    );
    assert!(
        legacy.active_project_id.is_none(),
        "기존 설정에는 활성 프로젝트가 없습니다"
    );
}
#[test]
fn language_defaults_to_english_and_persists_korean() {
    use deppilot_storage::config::Language;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    fs::write(&path, "{}").unwrap();
    let mut config = AppConfig::load(&path).unwrap();
    assert_eq!(config.settings.language, Language::English);
    config.settings.language = Language::Korean;
    config.save(&path).unwrap();
    assert_eq!(
        AppConfig::load(&path).unwrap().settings.language,
        Language::Korean
    );
}
#[test]
fn startup_check_defaults_disabled_and_persists_enabled() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    fs::write(&path, "{}").unwrap();
    let mut config = AppConfig::load(&path).unwrap();
    assert!(
        !config.settings.check_on_startup,
        "Startup checks should be disabled by default"
    );
    // A settings object saved before this option existed uses the same default.
    let mut legacy = serde_json::to_value(&config).unwrap();
    legacy
        .get_mut("settings")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("check_on_startup");
    fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert!(
        !AppConfig::load(&path).unwrap().settings.check_on_startup,
        "Missing option should default to disabled"
    );
    config.settings.check_on_startup = true;
    config.save(&path).unwrap();
    assert!(
        AppConfig::load(&path).unwrap().settings.check_on_startup,
        "Enabled startup checks should persist"
    );
}

#[test]
fn remembers_hide_up_to_date_preference_and_defaults_old_configs_to_visible() {
    let old: AppConfig = serde_json::from_str("{}").unwrap();
    assert!(!old.settings.hide_up_to_date_dependencies);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.json");
    let mut config = AppConfig::default();
    for hidden in [true, false] {
        config.settings.hide_up_to_date_dependencies = hidden;
        config.save(&path).unwrap();
        assert_eq!(
            AppConfig::load(&path)
                .unwrap()
                .settings
                .hide_up_to_date_dependencies,
            hidden
        );
    }
}
