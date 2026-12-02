use deppilot_storage::config::AppConfig;
use std::fs;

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
