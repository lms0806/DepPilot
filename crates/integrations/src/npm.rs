use deppilot_core::{Dependency, DependencyKind, Ecosystem};
use semver::Version;
use serde::Deserialize;
use std::{collections::BTreeMap, fs, io::Error as IoError, path::Path};
use thiserror::Error;
#[derive(Debug, Error)]
pub enum NpmError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Yaml(#[from] yaml_serde::Error),
    #[error("{0}")]
    Update(String),
}
#[derive(Deserialize, Default)]
struct Package {
    #[serde(default)]
    dependencies: BTreeMap<String, String>,
    #[serde(rename = "devDependencies", default)]
    dev_dependencies: BTreeMap<String, String>,
}
pub fn parse_manifest(path: &Path) -> Result<Vec<Dependency>, NpmError> {
    let p: Package = serde_json::from_str(&fs::read_to_string(path)?)?;
    let mut out = Vec::new();
    out.extend(
        p.dependencies
            .into_iter()
            .map(|(name, requirement)| Dependency {
                name,
                ecosystem: Ecosystem::Npm,
                requirement,
                current_version: None,
                kind: DependencyKind::Direct,
            }),
    );
    out.extend(
        p.dev_dependencies
            .into_iter()
            .map(|(name, requirement)| Dependency {
                name,
                ecosystem: Ecosystem::Npm,
                requirement,
                current_version: None,
                kind: DependencyKind::Development,
            }),
    );
    out.retain(|dependency| {
        !["workspace:", "link:", "file:"]
            .iter()
            .any(|prefix| dependency.requirement.trim().starts_with(prefix))
    });
    Ok(out)
}

/// Preserve the three supported npm requirement styles without widening fixed versions.
pub fn update_requirement(requirement: &str, version: &str) -> Result<String, NpmError> {
    let requirement = requirement.trim();
    let (prefix, current) = if let Some(current) = requirement.strip_prefix('^') {
        ("^", current)
    } else if let Some(current) = requirement.strip_prefix('~') {
        ("~", current)
    } else {
        ("", requirement)
    };
    if Version::parse(current).is_err() {
        return Err(NpmError::Update(format!(
            "버전 표기 '{requirement}'은 자동 업데이트를 지원하지 않습니다 (지원: ^버전, ~버전, 고정 버전)"
        )));
    }
    if Version::parse(version).is_err() {
        return Err(NpmError::Update(format!(
            "업데이트 버전 '{version}'이 올바르지 않습니다"
        )));
    }
    Ok(format!("{prefix}{version}"))
}

/// Read the current manifest, validate every selection, then write once.
/// Package managers install from this manifest rather than rewriting requirements via add/install specs.
pub fn update_manifest(
    path: &Path,
    updates: &[(&str, DependencyKind, &str)],
) -> Result<(), NpmError> {
    let updates = updates
        .iter()
        .map(|&(name, kind, version)| (name, kind, version, false))
        .collect::<Vec<_>>();
    update_manifest_targets(path, &updates)
}

pub fn update_manifest_targets(
    path: &Path,
    updates: &[(&str, DependencyKind, &str, bool)],
) -> Result<(), NpmError> {
    let mut manifest: serde_json::Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    for &(name, kind, version, pin_version) in updates {
        let section = match kind {
            DependencyKind::Direct => "dependencies",
            DependencyKind::Development => "devDependencies",
            _ => {
                return Err(NpmError::Update(format!(
                    "{name}: 지원하지 않는 npm 의존성 종류입니다"
                )));
            }
        };
        let entry = manifest
            .get_mut(section)
            .and_then(serde_json::Value::as_object_mut)
            .and_then(|dependencies| dependencies.get_mut(name))
            .ok_or_else(|| NpmError::Update(format!("{section}에서 {name}을 찾지 못했습니다")))?;
        let requirement = entry.as_str().ok_or_else(|| {
            NpmError::Update(format!("{section}.{name}의 버전이 문자열이 아닙니다"))
        })?;
        let updated = update_requirement(requirement, version)
            .map_err(|error| NpmError::Update(format!("{section}.{name}: {error}")))?;
        *entry = serde_json::Value::String(if pin_version {
            version.to_owned()
        } else {
            updated
        });
    }
    fs::write(
        path,
        format!("{}\n", serde_json::to_string_pretty(&manifest)?),
    )?;
    Ok(())
}

#[derive(Deserialize, Default)]
struct PackageLock {
    #[serde(default)]
    packages: BTreeMap<String, LockedPackage>,
}
#[derive(Deserialize, Default)]
struct LockedPackage {
    version: Option<String>,
}
pub fn apply_lock_versions(path: &Path, dependencies: &mut [Dependency]) -> Result<(), NpmError> {
    if !path.exists() {
        return Ok(());
    }
    let lock: PackageLock = serde_json::from_str(&fs::read_to_string(path)?)?;
    for dependency in dependencies {
        dependency.current_version = lock
            .packages
            .get(&format!("node_modules/{}", dependency.name))
            .and_then(|p| p.version.clone());
    }
    Ok(())
}

#[derive(Deserialize, Default)]
struct PnpmLock {
    #[serde(default)]
    importers: BTreeMap<String, PnpmImporter>,
}
#[derive(Deserialize, Default)]
struct PnpmImporter {
    #[serde(default)]
    dependencies: BTreeMap<String, PnpmEntry>,
    #[serde(rename = "devDependencies", default)]
    dev_dependencies: BTreeMap<String, PnpmEntry>,
}
#[derive(Deserialize)]
struct PnpmEntry {
    version: String,
}

pub fn apply_pnpm_lock_versions(
    path: &Path,
    dependencies: &mut [Dependency],
) -> Result<(), NpmError> {
    apply_pnpm_importer_versions(path, ".", dependencies)
}

pub fn apply_pnpm_importer_versions(
    path: &Path,
    importer_key: &str,
    dependencies: &mut [Dependency],
) -> Result<(), NpmError> {
    if !path.exists() {
        return Ok(());
    }
    let contents = fs::read_to_string(path)?;
    for document in yaml_serde::Deserializer::from_str(&contents) {
        let lock = PnpmLock::deserialize(document)?;
        let Some(importer) = lock.importers.get(importer_key) else {
            continue;
        };
        if importer.dependencies.is_empty() && importer.dev_dependencies.is_empty() {
            continue;
        }
        for dependency in &mut *dependencies {
            let entry = importer
                .dependencies
                .get(&dependency.name)
                .or_else(|| importer.dev_dependencies.get(&dependency.name));
            dependency.current_version = entry.and_then(|entry| {
                let version = entry.version.split('(').next().unwrap_or(&entry.version);
                Version::parse(version).ok().map(|_| version.to_owned())
            });
        }
        break;
    }
    Ok(())
}
