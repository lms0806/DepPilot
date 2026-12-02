use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Error as IoError,
    path::{Path, PathBuf},
};
use thiserror::Error;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisteredProject {
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    #[serde(default)]
    pub detected_from: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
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
impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_scan: true,
            scan_interval_minutes: 10,
            scan_interval_seconds: default_scan_interval_seconds(),
            last_scan_unix_seconds: None,
            check_vulnerabilities: true,
            check_updates: true,
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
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
        if config.settings.scan_interval_seconds == 10 {
            config.settings.scan_interval_seconds = 600;
            config.settings.scan_interval_minutes = 10;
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
