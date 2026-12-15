use crate::{
    models::{DependencyRow, ProjectUpgradePlan, SelectedUpdate},
    scan, ssh_update,
    validation::ValidationRunner,
};
use deppilot_core::{
    DependencyKind, Ecosystem, PackageManager, detect_package_manager, git, process::hidden_command,
};
use deppilot_integrations::{
    npm, process::ProcessRunner, transaction, validation::ProjectValidationResult,
};
use deppilot_storage::config::RegisteredProject;
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct UpdatePlanner;
impl UpdatePlanner {
    pub fn from_rows<'a>(
        index: usize,
        project: RegisteredProject,
        rows: impl IntoIterator<Item = &'a DependencyRow>,
    ) -> Result<ProjectUpgradePlan, String> {
        let selected = rows
            .into_iter()
            .map(|row| {
                let version = row
                    .latest
                    .as_ref()
                    .ok_or_else(|| "먼저 최신 버전 + OSV 검사를 실행하세요".to_owned())?;
                Ok(SelectedUpdate {
                    pin_version: false,
                    current_version: row.dependency.current_version.clone(),
                    name: row.dependency.name.clone(),
                    version: version.clone(),
                    kind: row.dependency.kind,
                    ecosystem: row.dependency.ecosystem,
                    manifest_path: row.manifest_path.clone(),
                    cargo_workspace: row.cargo_workspace,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::prepare(index, project, selected)
    }

    pub fn prepare(
        index: usize,
        project: RegisteredProject,
        selected: Vec<SelectedUpdate>,
    ) -> Result<ProjectUpgradePlan, String> {
        if selected.is_empty() {
            return Err("업데이트할 라이브러리를 먼저 선택하세요".into());
        }
        if project.ssh.is_some() {
            if selected.iter().any(|update| update.manifest_path.is_none()) {
                return Err("Scan the SSH project again before updating.".into());
            }
            return Ok(ProjectUpgradePlan {
                index,
                project,
                manager: None,
                protected_paths: Vec::new(),
                updates: selected,
            });
        }
        let project_path = project.path.clone();

        let has_npm_updates = selected
            .iter()
            .any(|update| update.ecosystem == Ecosystem::Npm);
        let manager = if has_npm_updates {
            Some(
                detect_package_manager(&project_path)
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| {
                        "packageManager 또는 지원하는 lockfile을 찾지 못했습니다".to_owned()
                    })?,
            )
        } else {
            None
        };
        if selected
            .iter()
            .any(|update| update.ecosystem == Ecosystem::Cargo && update.manifest_path.is_none())
        {
            return Err("Cargo.toml 경로를 확인할 수 없어 업데이트를 중단했습니다".into());
        }
        let mut protected_paths = selected
            .iter()
            .filter_map(|update| update.manifest_path.clone())
            .collect::<Vec<_>>();
        if has_npm_updates {
            protected_paths.push(project_path.join("package.json"));
            protected_paths.push(project_path.join("npm-shrinkwrap.json"));
            if let Some(manager) = manager {
                protected_paths.push(project_path.join(manager.lockfile()));
                if manager == PackageManager::Bun {
                    protected_paths.push(project_path.join("bun.lockb"));
                }
            }
        }
        if selected
            .iter()
            .any(|update| update.ecosystem == Ecosystem::Cargo)
        {
            protected_paths.push(project_path.join("Cargo.lock"));
        }
        protected_paths.sort();
        protected_paths.dedup();
        match git::paths_have_changes(&project_path, &protected_paths) {
            Ok(true) => {
                return Err(
                    "업데이트할 manifest 또는 lock 파일에 기존 변경이 있어 중단했습니다".into(),
                );
            }
            Err(error) => {
                return Err(format!("업데이트 대상 파일의 Git 상태 확인 실패: {error}"));
            }
            Ok(false) => {}
        }
        Ok(ProjectUpgradePlan {
            index,
            project,
            manager: manager.map(|manager| manager.as_str().to_owned()),
            updates: selected,
            protected_paths,
        })
    }
}

/// Runs the whole project transaction, including validation, outside the UI.
pub struct UpdateExecutor;
pub fn recover_pending_updates() -> Vec<String> {
    transaction::recover_pending()
}
impl UpdateExecutor {
    pub fn execute(
        plan: &ProjectUpgradePlan,
        cancel: &Arc<AtomicBool>,
        progress: impl FnMut(&str),
    ) -> ProjectValidationResult {
        if plan.project.ssh.is_some() {
            return ssh_update::execute(plan, cancel, progress);
        }
        Self::execute_with(
            plan,
            cancel,
            |plan| {
                if let Some(manager) = &plan.manager {
                    execute_npm_updates(manager, &plan.project.path, &plan.updates, cancel)?;
                }
                execute_cargo_updates(&plan.updates, cancel)
            },
            || {
                ValidationRunner::run(
                    &plan.project.name,
                    &plan.project.path,
                    cancel,
                    true,
                    progress,
                )
            },
        )
    }

    /// Injectable operation boundaries allow transaction tests without running package managers.
    pub fn execute_with(
        plan: &ProjectUpgradePlan,
        cancel: &Arc<AtomicBool>,
        update: impl FnOnce(&ProjectUpgradePlan) -> Result<(), String>,
        validate: impl FnOnce() -> ProjectValidationResult,
    ) -> ProjectValidationResult {
        let mut validation = ProjectValidationResult {
            project_name: plan.project.name.clone(),
            project_path: plan.project.path.clone(),
            commands: Vec::new(),
            error: None,
        };
        let outcome = transaction::run(&plan.protected_paths, || {
            if cancel.load(Ordering::Relaxed) {
                return Err("업데이트를 중단했습니다".into());
            }
            update(plan)?;
            verify_pinned_versions(plan)?;
            if cancel.load(Ordering::Relaxed) {
                return Err("업데이트를 중단했습니다".into());
            }
            validation = validate();
            if cancel.load(Ordering::Relaxed) {
                return Err("업데이트 검증을 중단했습니다".into());
            }
            if !validation.succeeded() {
                return Err(validation
                    .error
                    .clone()
                    .unwrap_or_else(|| "업데이트 검증 실패 또는 취소".into()));
            }
            Ok(())
        });
        if let Err(error) = outcome {
            validation.error = Some(error);
        }
        validation
    }
}

pub(crate) fn verify_pinned_versions(plan: &ProjectUpgradePlan) -> Result<(), String> {
    if !plan.updates.iter().any(|update| update.pin_version) {
        return Ok(());
    }
    let (rows, errors) = scan::project_dependencies(plan.index, &plan.project);
    if !errors.is_empty() {
        return Err(format!(
            "업데이트 목표 버전 확인 실패: {}",
            errors.join("; ")
        ));
    }
    for update in plan.updates.iter().filter(|update| update.pin_version) {
        let installed = rows
            .iter()
            .find(|row| row.identity().matches_update(update))
            .and_then(|row| row.dependency.current_version.as_deref());
        if installed != Some(update.version.as_str()) {
            return Err(format!(
                "{}: 목표 버전 {}과 lockfile 버전 {}이 일치하지 않습니다",
                update.name,
                update.version,
                installed.unwrap_or("확인 불가")
            ));
        }
    }
    Ok(())
}

fn execute_npm_updates(
    manager: &str,
    project_path: &Path,
    updates: &[SelectedUpdate],
    cancel: &AtomicBool,
) -> Result<(), String> {
    execute_npm_updates_with(manager, project_path, updates, |command, description| {
        run_update_command(command, description, cancel)
    })
}

/// Update npm manifest requirements and invoke an injectable package-manager runner.
pub fn execute_npm_updates_with(
    manager: &str,
    project_path: &Path,
    updates: &[SelectedUpdate],
    run: impl FnOnce(Command, &str) -> Result<(), String>,
) -> Result<(), String> {
    if !matches!(manager, "npm" | "pnpm" | "yarn" | "bun") {
        return Err(format!("지원하지 않는 패키지 관리자: {manager}"));
    }
    let selected = updates
        .iter()
        .filter(|update| update.ecosystem == Ecosystem::Npm)
        .map(|update| {
            (
                update.name.as_str(),
                update.kind,
                update.version.as_str(),
                update.pin_version,
            )
        })
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Ok(());
    }
    npm::update_manifest_targets(&project_path.join("package.json"), &selected)
        .map_err(|error| error.to_string())?;
    let executable = if cfg!(windows) {
        format!("{manager}.cmd")
    } else {
        manager.to_owned()
    };
    let mut command = hidden_command(executable);
    command.current_dir(project_path).arg("install");
    if manager == "pnpm" {
        command.arg("--no-frozen-lockfile");
    }
    run(command, &format!("{manager} install"))
}

fn execute_cargo_updates(updates: &[SelectedUpdate], cancel: &AtomicBool) -> Result<(), String> {
    execute_cargo_updates_with(updates, |command, description| {
        run_update_command(command, description, cancel)
    })
}

/// Injectable Cargo runner, shared by workspace and standalone upgrades.
pub fn execute_cargo_updates_with(
    updates: &[SelectedUpdate],
    mut run: impl FnMut(Command, &str) -> Result<(), String>,
) -> Result<(), String> {
    for update in updates
        .iter()
        .filter(|update| update.ecosystem == Ecosystem::Cargo)
    {
        let Some(manifest_path) = &update.manifest_path else {
            return Err(format!("{}의 Cargo.toml 경로가 없습니다", update.name));
        };
        let requirement = if update.pin_version {
            format!("={}", update.version)
        } else {
            update.version.clone()
        };
        let package = format!("{}@{requirement}", update.name);
        if update.cargo_workspace {
            let current_version = update.current_version.as_deref().ok_or_else(|| {
                format!(
                    "{}의 현재 버전을 확인할 수 없습니다. 다시 Scan하세요",
                    update.name
                )
            })?;
            let current_package = format!("{}@{current_version}", update.name);
            update_workspace_dependency(manifest_path, &update.name, &requirement)?;
            let mut command = hidden_command("cargo");
            command
                .arg("update")
                .arg("-p")
                .arg(&current_package)
                .arg("--precise")
                .arg(&update.version)
                .arg("--manifest-path")
                .arg(manifest_path);
            run(
                command,
                &format!(
                    "cargo update -p {current_package} --precise {}",
                    update.version
                ),
            )?;
            continue;
        }
        let mut command = hidden_command("cargo");
        command
            .arg("add")
            .arg(&package)
            .arg("--manifest-path")
            .arg(manifest_path);
        match update.kind {
            DependencyKind::Direct => {}
            DependencyKind::Development => {
                command.arg("--dev");
            }
            DependencyKind::Build => {
                command.arg("--build");
            }
            DependencyKind::Transitive => {
                return Err(format!(
                    "전이 의존성 {}은 직접 업데이트할 수 없습니다",
                    update.name
                ));
            }
        }
        run(command, &format!("cargo add {package}"))?;
    }
    Ok(())
}

fn update_workspace_dependency(
    manifest_path: &Path,
    dependency_name: &str,
    version: &str,
) -> Result<(), String> {
    use toml_edit::{DocumentMut, Item, Value};

    let source = fs::read_to_string(manifest_path)
        .map_err(|error| format!("{} 읽기 실패: {error}", manifest_path.display()))?;
    let mut document = source
        .parse::<DocumentMut>()
        .map_err(|error| format!("{} 파싱 실패: {error}", manifest_path.display()))?;
    let dependency = document
        .get_mut("workspace")
        .and_then(Item::as_table_mut)
        .and_then(|workspace| workspace.get_mut("dependencies"))
        .and_then(Item::as_table_like_mut)
        .and_then(|dependencies| dependencies.get_mut(dependency_name))
        .ok_or_else(|| {
            format!("[workspace.dependencies]에서 {dependency_name}을 찾지 못했습니다")
        })?;
    match dependency {
        Item::Value(Value::String(_)) => {
            *dependency = toml_edit::value(version);
        }
        Item::Value(Value::InlineTable(table)) => {
            table.insert("version", Value::from(version));
        }
        Item::Table(table) => {
            table["version"] = toml_edit::value(version);
        }
        _ => {
            return Err(format!(
                "{dependency_name}의 workspace 의존성 형식을 업데이트할 수 없습니다"
            ));
        }
    }
    fs::write(manifest_path, document.to_string())
        .map_err(|error| format!("{} 저장 실패: {error}", manifest_path.display()))
}

fn run_update_command(
    command: Command,
    description: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let output =
        ProcessRunner::run(command, cancel).map_err(|error| format!("{description}: {error}"))?;
    if output.cancelled {
        Err(format!("{description}: 업데이트를 중단했습니다"))
    } else if output.success {
        Ok(())
    } else {
        Err(format!("{description}: {}", output.output.trim()))
    }
}

#[cfg(test)]
#[path = "../tests/unit/update_process_test.rs"]
mod tests;
