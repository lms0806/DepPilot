use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Error as IoError,
    path::{Path, PathBuf},
};
use thiserror::Error;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisteredProject {
    #[serde(default)]
    pub ssh: Option<SshProject>,
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    #[serde(default)]
    pub detected_from: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshProject {
    #[serde(default)]
    pub root_group: Option<String>,
    #[serde(default)]
    pub session_name: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub private_key: Option<PathBuf>,
    pub host: String,
    pub path: String,
}
fn default_ssh_port() -> u16 {
    22
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub hide_up_to_date_dependencies: bool,
    #[serde(default = "default_check_on_startup")]
    pub check_on_startup: bool,
    #[serde(default)]
    pub language: Language,
    #[serde(default)]
    pub same_file_system: bool,
    pub auto_scan: bool,
    pub scan_interval_minutes: u64,
    #[serde(default = "default_scan_interval_seconds")]
    pub scan_interval_seconds: u64,
    #[serde(default)]
    pub last_scan_unix_seconds: Option<u64>,
    pub check_vulnerabilities: bool,
    pub check_updates: bool,
}
fn default_scan_interval_seconds() -> u64 {
    600
}
fn default_check_on_startup() -> bool {
    false
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            hide_up_to_date_dependencies: false,
            check_on_startup: default_check_on_startup(),
            language: Language::English,
            same_file_system: false,
            auto_scan: true,
            scan_interval_minutes: 10,
            scan_interval_seconds: default_scan_interval_seconds(),
            last_scan_unix_seconds: None,
            check_vulnerabilities: true,
            check_updates: true,
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    English,
    Korean,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub ssh_sessions: Vec<SshProject>,
    #[serde(default)]
    pub selected_project_ids: HashSet<String>,
    #[serde(default)]
    pub active_project_id: Option<String>,
    #[serde(default)]
    pub projects: Vec<RegisteredProject>,
    #[serde(default)]
    pub settings: Settings,
}
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("OS 설정 디렉터리를 찾을 수 없습니다")]
    NoConfigDir,
}
impl AppConfig {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let mut config: Self = serde_json::from_str(&fs::read_to_string(path)?)?;
        let mut ids = HashSet::new();
        let mut migrated = false;
        for project in &mut config.projects {
            if project.id.trim().is_empty() || !ids.insert(project.id.clone()) {
                project.id = new_project_id();
                while !ids.insert(project.id.clone()) {
                    project.id = new_project_id();
                }
                migrated = true;
            }
        }
        if config.settings.scan_interval_seconds == 10 {
            config.settings.scan_interval_seconds = 600;
            config.settings.scan_interval_minutes = 10;
        }
        if migrated {
            config.save(path)?;
        }
        Ok(config)
    }
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }
}
pub fn default_config_path() -> Result<PathBuf, ConfigError> {
    directories::ProjectDirs::from("dev", "DepPilot", "DepPilot")
        .map(|d| d.config_dir().join("config.json"))
        .ok_or(ConfigError::NoConfigDir)
}

/// Stable registration identity, independent of display name and folder location.
pub fn new_project_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
