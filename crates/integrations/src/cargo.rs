use deppilot_core::{Dependency, DependencyKind, Ecosystem};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use thiserror::Error;
#[derive(Debug, Error)]
pub enum CargoManifestError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("cargo metadata 실행 실패: {0}")]
    Metadata(String),
}

#[derive(Debug)]
pub struct WorkspaceCrate {
    pub name: String,
    pub manifest_path: PathBuf,
    pub dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
    workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct MetadataPackage {
    id: String,
    name: String,
    manifest_path: PathBuf,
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

pub fn parse_workspace(root: &Path) -> Result<Vec<WorkspaceCrate>, CargoManifestError> {
    let manifest_path = root.join("Cargo.toml");
    let output = Command::new("cargo")
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(&manifest_path)
        .output()?;
    if !output.status.success() {
        return Err(CargoManifestError::Metadata(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let metadata: Metadata = serde_json::from_slice(&output.stdout)?;
    let workspace_members = metadata
        .workspace_members
        .into_iter()
        .collect::<HashSet<_>>();
    let mut crates = metadata
        .packages
        .into_iter()
        .filter(|package| workspace_members.contains(&package.id))
        .map(|package| {
            let dependencies = parse_manifest(&package.manifest_path)?;
            Ok(WorkspaceCrate {
                name: package.name,
                manifest_path: package.manifest_path,
                dependencies,
            })
        })
        .collect::<Result<Vec<_>, CargoManifestError>>()?;
    let workspace_crate_names = crates
        .iter()
        .map(|workspace_crate| workspace_crate.name.clone())
        .collect::<HashSet<_>>();
    for workspace_crate in &mut crates {
        workspace_crate
            .dependencies
            .retain(|dependency| !workspace_crate_names.contains(&dependency.name));
    }
    crates.sort_by(|left, right| left.manifest_path.cmp(&right.manifest_path));
    Ok(crates)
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
