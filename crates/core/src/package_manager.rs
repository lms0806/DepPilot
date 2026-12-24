use serde_json::Value;
use std::{fs, io::Error as IoError, path::Path};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackageManager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

impl PackageManager {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }

    pub const fn lockfile(self) -> &'static str {
        match self {
            Self::Npm => "package-lock.json",
            Self::Pnpm => "pnpm-lock.yaml",
            Self::Yarn => "yarn.lock",
            Self::Bun => "bun.lock",
        }
    }
}

#[derive(Debug, Error)]
pub enum PackageManagerError {
    #[error("package.json 읽기 실패: {0}")]
    Io(#[from] IoError),
    #[error("package.json 파싱 실패: {0}")]
    Json(#[from] serde_json::Error),
    #[error("지원하지 않는 packageManager 값: {0}")]
    Unsupported(String),
    #[error("packageManager와 lockfile이 충돌합니다: {0}")]
    Conflict(String),
}

pub fn detect_package_manager(root: &Path) -> Result<Option<PackageManager>, PackageManagerError> {
    let declared = declared_manager(root)?;
    let mut locked = Vec::new();
    for (manager, files) in [
        (
            PackageManager::Npm,
            &["package-lock.json", "npm-shrinkwrap.json"][..],
        ),
        (PackageManager::Pnpm, &["pnpm-lock.yaml"][..]),
        (PackageManager::Yarn, &["yarn.lock"][..]),
        (PackageManager::Bun, &["bun.lock", "bun.lockb"][..]),
    ] {
        if files.iter().any(|file| root.join(file).is_file()) {
            locked.push(manager);
        }
    }

    if let Some(manager) = declared {
        if locked.iter().any(|locked| *locked != manager) {
            return Err(PackageManagerError::Conflict(format!(
                "package.json은 {}을 지정했지만 {} lockfile도 존재합니다",
                manager.as_str(),
                locked
                    .iter()
                    .map(|manager| manager.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        return Ok(Some(manager));
    }

    match locked.as_slice() {
        [] => inherited_pnpm_manager(root),
        [manager] => Ok(Some(*manager)),
        managers => Err(PackageManagerError::Conflict(format!(
            "여러 패키지 관리자의 lockfile이 존재합니다: {}",
            managers
                .iter()
                .map(|manager| manager.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn inherited_pnpm_manager(root: &Path) -> Result<Option<PackageManager>, PackageManagerError> {
    if !root.join("package.json").is_file() {
        return Ok(None);
    }
    for ancestor in root.ancestors().skip(1) {
        if ancestor.join("pnpm-workspace.yaml").is_file() {
            return match detect_package_manager(ancestor)? {
                Some(PackageManager::Pnpm) | None => Ok(Some(PackageManager::Pnpm)),
                Some(manager) => Err(PackageManagerError::Conflict(format!(
                    "pnpm-workspace.yaml과 {} 패키지 관리자 선언이 충돌합니다",
                    manager.as_str()
                ))),
            };
        }
        if ancestor.join("package.json").is_file() {
            break;
        }
    }
    Ok(None)
}

fn declared_manager(root: &Path) -> Result<Option<PackageManager>, PackageManagerError> {
    let path = root.join("package.json");
    if !path.is_file() {
        return Ok(None);
    }
    let manifest: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let Some(value) = manifest.get("packageManager") else {
        return Ok(None);
    };
    let Some(value) = value.as_str() else {
        return Err(PackageManagerError::Unsupported(value.to_string()));
    };
    let name = value.split_once('@').map_or(value, |(name, _)| name);
    match name {
        "npm" => Ok(Some(PackageManager::Npm)),
        "pnpm" => Ok(Some(PackageManager::Pnpm)),
        "yarn" => Ok(Some(PackageManager::Yarn)),
        "bun" => Ok(Some(PackageManager::Bun)),
        _ => Err(PackageManagerError::Unsupported(value.to_owned())),
    }
}
