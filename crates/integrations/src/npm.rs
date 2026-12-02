use deppilot_core::{Dependency, DependencyKind, Ecosystem};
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
    Yaml(#[from] serde_yaml::Error),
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
    Ok(out)
}

pub fn update_spec(package_name: &str, version: &str) -> String {
    format!("{package_name}@^{version}")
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
    if !path.exists() {
        return Ok(());
    }
    let contents = fs::read_to_string(path)?;
    for document in serde_yaml::Deserializer::from_str(&contents) {
        let lock = PnpmLock::deserialize(document)?;
        let Some(importer) = lock.importers.get(".") else {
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
            dependency.current_version = entry.map(|entry| {
                entry
                    .version
                    .split('(')
                    .next()
                    .unwrap_or(&entry.version)
                    .to_owned()
            });
        }
        break;
    }
    Ok(())
}
