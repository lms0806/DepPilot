use crate::models::DependencyRow;
use crate::ssh;
use deppilot_integrations::{cargo, node_lock, npm};
use deppilot_storage::config::RegisteredProject;

pub fn project_dependencies(
    index: usize,
    project: &RegisteredProject,
) -> (Vec<DependencyRow>, Vec<String>) {
    if let Some(source) = &project.ssh {
        return ssh::dependencies(index, project, source);
    }
    scan_files(index, project, false)
}

pub(crate) fn scan_files(
    index: usize,
    project: &RegisteredProject,
    snapshot: bool,
) -> (Vec<DependencyRow>, Vec<String>) {
    let mut parsed = Vec::new();
    let mut errors = Vec::new();
    if project.path.join("package.json").exists() {
        match npm::parse_manifest(&project.path.join("package.json")) {
            Ok(mut dependencies) => {
                if let Err(error) = node_lock::apply_versions(&project.path, &mut dependencies) {
                    errors.push(format!("{}: {error}", project.name));
                }
                parsed.extend(
                    dependencies
                        .into_iter()
                        .map(|dependency| (None, None, false, dependency)),
                );
            }
            Err(error) => errors.push(format!("{}: package.json: {error}", project.name)),
        }
    }
    if project.path.join("Cargo.toml").exists() && project.path.join("Cargo.lock").exists() {
        let workspace = if snapshot {
            cargo::parse_snapshot_workspace(&project.path)
        } else {
            cargo::parse_workspace(&project.path)
        };
        match workspace {
            Ok(workspace_crates) => {
                // All member manifests share this root lock snapshot, including
                // dependencies declared only in a member. Ignore member lockfiles.
                let lock_versions =
                    cargo::CargoLockVersions::read(&project.path.join("Cargo.lock"));
                for workspace_crate in workspace_crates {
                    let crate_name = workspace_crate.name;
                    let manifest_path = workspace_crate.manifest_path;
                    let cargo_workspace = workspace_crate.is_workspace;
                    let mut dependencies = workspace_crate.dependencies;
                    match &lock_versions {
                        Ok(versions) => versions.apply(&mut dependencies),
                        Err(error) => errors.push(format!(
                            "{} / {}: Cargo.lock: {error}",
                            project.name, crate_name
                        )),
                    }
                    parsed.extend(dependencies.into_iter().map(|dependency| {
                        (
                            Some(crate_name.clone()),
                            Some(manifest_path.clone()),
                            cargo_workspace,
                            dependency,
                        )
                    }));
                }
            }
            Err(error) => errors.push(format!("{}: Cargo workspace: {error}", project.name)),
        }
    }
    let rows = parsed
        .into_iter()
        .map(
            |(crate_name, manifest_path, cargo_workspace, dependency)| DependencyRow {
                project_id: project.id.clone(),
                project_index: index,
                project_name: project.name.clone(),
                crate_name,
                manifest_path,
                cargo_workspace,
                dependency,
                latest: None,
            },
        )
        .collect();
    (rows, errors)
}
