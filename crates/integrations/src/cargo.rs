use deppilot_core::{Dependency, DependencyKind, Ecosystem};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path};
use thiserror::Error;
#[derive(Debug, Error)]
pub enum CargoManifestError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
}
#[derive(Deserialize, Default)]
struct Manifest {
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
    #[serde(rename = "dev-dependencies", default)]
    dev_dependencies: BTreeMap<String, toml::Value>,
    #[serde(rename = "build-dependencies", default)]
    build_dependencies: BTreeMap<String, toml::Value>,
}
fn requirement(v: &toml::Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| {
            v.get("version")
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "*".into())
}
pub fn parse_manifest(path: &Path) -> Result<Vec<Dependency>, CargoManifestError> {
    let p: Manifest = toml::from_str(&fs::read_to_string(path)?)?;
    let mut out = Vec::new();
    out.extend(p.dependencies.into_iter().map(|(name, v)| Dependency {
        name,
        ecosystem: Ecosystem::Cargo,
        requirement: requirement(&v),
        current_version: None,
        kind: DependencyKind::Direct,
    }));
    out.extend(p.dev_dependencies.into_iter().map(|(name, v)| Dependency {
        name,
        ecosystem: Ecosystem::Cargo,
        requirement: requirement(&v),
        current_version: None,
        kind: DependencyKind::Development,
    }));
    out.extend(
        p.build_dependencies
            .into_iter()
            .map(|(name, v)| Dependency {
                name,
                ecosystem: Ecosystem::Cargo,
                requirement: requirement(&v),
                current_version: None,
                kind: DependencyKind::Development,
            }),
    );
    Ok(out)
}

#[derive(Deserialize, Default)]
struct CargoLock {
    #[serde(default)]
    package: Vec<LockedPackage>,
}
#[derive(Deserialize)]
struct LockedPackage {
    name: String,
    version: String,
}
pub fn apply_lock_versions(
    path: &Path,
    dependencies: &mut [Dependency],
) -> Result<(), CargoManifestError> {
    if !path.exists() {
        return Ok(());
    }
    let lock: CargoLock = toml::from_str(&fs::read_to_string(path)?)?;
    for dependency in dependencies {
        dependency.current_version = lock
            .package
            .iter()
            .find(|p| p.name == dependency.name)
            .map(|p| p.version.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_build_dependencies() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = directory.path().join("Cargo.toml");
        fs::write(
            &manifest,
            "[package]\nname='demo'\nversion='0.1.0'\n[build-dependencies]\ntauri-build='2.8.0'\n",
        )
        .unwrap();
        let dependencies = parse_manifest(&manifest).unwrap();
        assert_eq!(dependencies.len(), 1);
        assert_eq!(dependencies[0].name, "tauri-build");
        assert_eq!(dependencies[0].requirement, "2.8.0");
    }
}
