use deppilot_core::{Dependency, DependencyKind, Ecosystem, process::hidden_command};
use semver::{Version, VersionReq};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Error as IoError,
    path::{Path, PathBuf},
};
use thiserror::Error;
use toml::de::Error as TomlError;
#[derive(Debug, Error)]
pub enum CargoManifestError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error(transparent)]
    Toml(#[from] TomlError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("cargo metadata 실행 실패: {0}")]
    Metadata(String),
}

#[derive(Debug)]
pub struct WorkspaceCrate {
    pub name: String,
    pub manifest_path: PathBuf,
    pub is_workspace: bool,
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
    #[serde(default)]
    workspace: WorkspaceManifest,
}

#[derive(Deserialize, Default)]
struct WorkspaceManifest {
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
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
    Ok(parse_dependency_sections(p, false))
}

fn is_workspace_inherited(value: &toml::Value) -> bool {
    value
        .get("workspace")
        .and_then(toml::Value::as_bool)
        .unwrap_or(false)
}

fn parse_dependency_sections(p: Manifest, exclude_workspace_inherited: bool) -> Vec<Dependency> {
    let mut out = Vec::new();
    out.extend(p.dependencies.into_iter().filter_map(|(name, v)| {
        if exclude_workspace_inherited && is_workspace_inherited(&v) {
            return None;
        }
        Some(Dependency {
            name,
            ecosystem: Ecosystem::Cargo,
            requirement: requirement(&v),
            current_version: None,
            kind: DependencyKind::Direct,
        })
    }));
    out.extend(p.dev_dependencies.into_iter().filter_map(|(name, v)| {
        if exclude_workspace_inherited && is_workspace_inherited(&v) {
            return None;
        }
        Some(Dependency {
            name,
            ecosystem: Ecosystem::Cargo,
            requirement: requirement(&v),
            current_version: None,
            kind: DependencyKind::Development,
        })
    }));
    out.extend(p.build_dependencies.into_iter().filter_map(|(name, v)| {
        if exclude_workspace_inherited && is_workspace_inherited(&v) {
            return None;
        }
        Some(Dependency {
            name,
            ecosystem: Ecosystem::Cargo,
            requirement: requirement(&v),
            current_version: None,
            kind: DependencyKind::Build,
        })
    }));
    out
}

pub fn parse_workspace(root: &Path) -> Result<Vec<WorkspaceCrate>, CargoManifestError> {
    let manifest_path = root.join("Cargo.toml");
    let root_manifest: Manifest = toml::from_str(&fs::read_to_string(&manifest_path)?)?;
    let workspace_dependencies = root_manifest
        .workspace
        .dependencies
        .into_iter()
        .map(|(name, value)| Dependency {
            name,
            ecosystem: Ecosystem::Cargo,
            requirement: requirement(&value),
            current_version: None,
            kind: DependencyKind::Direct,
        })
        .collect::<Vec<_>>();
    let output = hidden_command("cargo")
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
            let manifest: Manifest = toml::from_str(&fs::read_to_string(&package.manifest_path)?)?;
            let dependencies = parse_dependency_sections(manifest, true);
            Ok(WorkspaceCrate {
                name: package.name,
                manifest_path: package.manifest_path,
                is_workspace: false,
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
    let workspace_dependencies = workspace_dependencies
        .into_iter()
        .filter(|dependency| !workspace_crate_names.contains(&dependency.name))
        .collect::<Vec<_>>();
    if !workspace_dependencies.is_empty() {
        crates.push(WorkspaceCrate {
            name: "workspace".into(),
            manifest_path,
            is_workspace: true,
            dependencies: workspace_dependencies,
        });
    }
    crates.sort_by(|left, right| left.manifest_path.cmp(&right.manifest_path));
    Ok(crates)
}

/// Read a manifest-only SSH snapshot without invoking Cargo on the local machine.
pub fn parse_snapshot_workspace(root: &Path) -> Result<Vec<WorkspaceCrate>, CargoManifestError> {
    let mut directories = vec![root.to_owned()];
    let mut manifests = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                directories.push(entry.path());
            } else if entry.file_name() == "Cargo.toml" {
                manifests.push(entry.path());
            }
        }
    }
    let mut crates = Vec::new();
    let mut names = HashSet::new();
    for path in manifests {
        let text = fs::read_to_string(&path)?;
        let document: toml::Value = toml::from_str(&text)?;
        let manifest: Manifest = toml::from_str(&text)?;
        let workspace = manifest.workspace.dependencies.clone();
        if let Some(name) = document
            .get("package")
            .and_then(|value| value.get("name"))
            .and_then(toml::Value::as_str)
        {
            names.insert(name.to_owned());
            crates.push(WorkspaceCrate {
                name: name.to_owned(),
                manifest_path: path.clone(),
                is_workspace: false,
                dependencies: parse_dependency_sections(manifest, true),
            });
        }
        if !workspace.is_empty() {
            crates.push(WorkspaceCrate {
                name: "workspace".into(),
                manifest_path: path,
                is_workspace: true,
                dependencies: workspace
                    .into_iter()
                    .filter(|(_, value)| value.get("path").is_none())
                    .map(|(name, value)| Dependency {
                        name,
                        ecosystem: Ecosystem::Cargo,
                        requirement: requirement(&value),
                        current_version: None,
                        kind: DependencyKind::Direct,
                    })
                    .collect(),
            });
        }
    }
    for item in &mut crates {
        item.dependencies
            .retain(|dependency| !names.contains(&dependency.name));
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

/// A scan-local lockfile snapshot, reusable across all workspace members.
pub struct CargoLockVersions {
    packages: BTreeMap<String, Vec<(Version, String)>>,
}

impl CargoLockVersions {
    pub fn read(path: &Path) -> Result<Self, CargoManifestError> {
        let lock: CargoLock = toml::from_str(&fs::read_to_string(path)?)?;
        let mut packages: BTreeMap<String, Vec<(Version, String)>> = BTreeMap::new();
        for package in lock.package {
            if let Ok(version) = Version::parse(&package.version) {
                packages
                    .entry(package.name)
                    .or_default()
                    .push((version, package.version));
            }
        }
        Ok(Self { packages })
    }

    pub fn apply(&self, dependencies: &mut [Dependency]) {
        for dependency in dependencies {
            let requirement = VersionReq::parse(&dependency.requirement).ok();
            dependency.current_version = self
                .packages
                .get(&dependency.name)
                .into_iter()
                .flatten()
                .filter(|(version, _)| {
                    requirement
                        .as_ref()
                        .is_none_or(|requirement| requirement.matches(version))
                })
                .max_by(|(left, _), (right, _)| left.cmp(right))
                .map(|(_, version)| version.clone());
        }
    }
}

pub fn apply_lock_versions(
    path: &Path,
    dependencies: &mut [Dependency],
) -> Result<(), CargoManifestError> {
    if !path.exists() {
        return Ok(());
    }
    CargoLockVersions::read(path)?.apply(dependencies);
    Ok(())
}
