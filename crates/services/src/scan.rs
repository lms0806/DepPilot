use crate::models::DependencyRow;
use deppilot_integrations::{cargo, npm};
use deppilot_storage::config::RegisteredProject;

pub fn project_dependencies(
    index: usize,
    project: &RegisteredProject,
) -> (Vec<DependencyRow>, Vec<String>) {
    let mut parsed = Vec::new();
    let mut errors = Vec::new();
    if project.path.join("package.json").exists() {
        match npm::parse_manifest(&project.path.join("package.json")) {
            Ok(mut dependencies) => {
                let package_lock = project.path.join("package-lock.json");
                if package_lock.exists() {
                    if let Err(error) = npm::apply_lock_versions(&package_lock, &mut dependencies) {
                        errors.push(format!("{}: package-lock.json: {error}", project.name));
                    }
                } else if let Err(error) = npm::apply_pnpm_lock_versions(
                    &project.path.join("pnpm-lock.yaml"),
                    &mut dependencies,
                ) {
                    errors.push(format!("{}: pnpm-lock.yaml: {error}", project.name));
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
        match cargo::parse_workspace(&project.path) {
            Ok(workspace_crates) => {
                for workspace_crate in workspace_crates {
                    let crate_name = workspace_crate.name;
                    let manifest_path = workspace_crate.manifest_path;
                    let cargo_workspace = workspace_crate.is_workspace;
                    let mut dependencies = workspace_crate.dependencies;
                    if let Err(error) = cargo::apply_lock_versions(
                        &project.path.join("Cargo.lock"),
                        &mut dependencies,
                    ) {
                        errors.push(format!(
                            "{} / {}: Cargo.lock: {error}",
                            project.name, crate_name
                        ));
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
