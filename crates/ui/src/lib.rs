use deppilot_core::{
    Dependency, DependencyKind, Ecosystem, ProjectScanner, ScanOptions, Severity, UpdateKind,
    Vulnerability, classify_update, summarize_updates,
};
use deppilot_integrations::{audit, cargo, npm, osv, registry::HttpRegistry};
use deppilot_storage::config::{AppConfig, RegisteredProject, default_config_path};
use gpui::{
    App, Context, Entity, IntoElement, PathPromptOptions, Render, SharedString, Window, div,
    prelude::*, px, rgb,
};
use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod commit_input;
use commit_input::CommitInput;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Dashboard,
    Projects,
    Dependencies,
    Security,
    Git,
    Settings,
}
#[derive(Clone)]
struct DependencyRow {
    project_index: usize,
    project_name: String,
    crate_name: Option<String>,
    manifest_path: Option<PathBuf>,
    cargo_workspace: bool,
    dependency: Dependency,
    latest: Option<String>,
}

#[derive(Clone)]
struct SecurityFinding {
    project_name: String,
    crate_name: Option<String>,
    dependency_name: String,
    vulnerability: Vulnerability,
}

#[derive(Clone)]
struct RequestFailure {
    project_name: String,
    crate_name: Option<String>,
    dependency_name: String,
    request: &'static str,
    message: String,
}

struct SelectedUpdate {
    name: String,
    version: String,
    kind: DependencyKind,
    ecosystem: Ecosystem,
    manifest_path: Option<PathBuf>,
    cargo_workspace: bool,
}

pub struct DepPilotView {
    page: Page,
    config: AppConfig,
    config_path: PathBuf,
    selected_project: Option<usize>,
    selected_projects: HashSet<usize>,
    dependencies: Vec<DependencyRow>,
    vulnerabilities: Vec<SecurityFinding>,
    request_failures: Vec<RequestFailure>,
    security_checked: bool,
    git_status: Option<deppilot_core::git::GitStatus>,
    git_diff: String,
    git_diff_staged: bool,
    git_unstaged_files: Vec<deppilot_core::git::ChangedFile>,
    git_staged_files: Vec<deppilot_core::git::ChangedFile>,
    selected_git_file: Option<String>,
    status: String,
    busy: bool,
    selected_dependencies: HashSet<String>,
    collapsed_dependency_projects: HashSet<usize>,
    collapsed_security_projects: HashSet<String>,
    hide_up_to_date_dependencies: bool,
    upgrade_confirmation: bool,
    commit_input: Entity<CommitInput>,
    auto_check_generation: u64,
}

impl DepPilotView {
    fn new(cx: &mut Context<Self>) -> Self {
        let config_path = default_config_path().unwrap_or_else(|_| PathBuf::from("config.json"));
        let (config, status) = match AppConfig::load(&config_path) {
            Ok(c) => (c, "준비됨".into()),
            Err(e) => (AppConfig::default(), format!("설정 로드 실패: {e}")),
        };
        let mut view = Self {
            page: Page::Dashboard,
            config,
            config_path,
            selected_project: None,
            selected_projects: HashSet::new(),
            dependencies: vec![],
            vulnerabilities: vec![],
            request_failures: vec![],
            security_checked: false,
            git_status: None,
            git_diff: String::new(),
            git_diff_staged: false,
            git_unstaged_files: Vec::new(),
            git_staged_files: Vec::new(),
            selected_git_file: None,
            status,
            busy: false,
            selected_dependencies: HashSet::new(),
            collapsed_dependency_projects: HashSet::new(),
            collapsed_security_projects: HashSet::new(),
            hide_up_to_date_dependencies: false,
            upgrade_confirmation: false,
            commit_input: cx.new(CommitInput::new),
            auto_check_generation: 0,
        };
        view.restart_auto_check(cx);
        view
    }
    fn save(&mut self) {
        self.status = match self.config.save(&self.config_path) {
            Ok(()) => "설정을 저장했습니다".into(),
            Err(e) => format!("설정 저장 실패: {e}"),
        };
    }
    fn restart_auto_check(&mut self, cx: &mut Context<Self>) {
        self.auto_check_generation = self.auto_check_generation.wrapping_add(1);
        if !self.config.settings.auto_scan {
            return;
        }
        let generation = self.auto_check_generation;
        let interval = Duration::from_secs(self.config.settings.scan_interval_seconds.max(1));
        let timer = cx.background_executor().timer(interval);
        cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |this, cx| {
                if this.auto_check_generation != generation || !this.config.settings.auto_scan {
                    return;
                }
                if !this.busy {
                    this.run_auto_check(cx);
                }
                this.restart_auto_check(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn run_auto_check(&mut self, cx: &mut Context<Self>) {
        self.selected_projects = self
            .config
            .projects
            .iter()
            .enumerate()
            .filter_map(|(index, project)| project.enabled.then_some(index))
            .collect();
        self.selected_project = self.selected_projects.iter().copied().min();
        if self.selected_projects.is_empty() {
            self.status = "자동 검사 대기: 활성화된 프로젝트가 없습니다".into();
            return;
        }
        self.scan_selected();
        if self.dependencies.is_empty() {
            self.status = "자동 검사 완료: 확인할 의존성이 없습니다".into();
            return;
        }
        self.status = "예약된 최신 버전 + OSV 검사를 시작합니다".into();
        self.check_network(cx);
    }
    fn set_auto_check_interval(&mut self, seconds: u64, cx: &mut Context<Self>) {
        self.config.settings.auto_scan = true;
        self.config.settings.scan_interval_seconds = seconds;
        self.config.settings.scan_interval_minutes = seconds / 60;
        self.save();
        self.status = format!(
            "자동 검사 간격을 {}로 설정했습니다",
            interval_label(seconds)
        );
        self.restart_auto_check(cx);
    }
    fn disable_auto_check(&mut self, cx: &mut Context<Self>) {
        self.config.settings.auto_scan = false;
        self.save();
        self.status = "자동 검사를 껐습니다".into();
        self.restart_auto_check(cx);
    }
    fn add_folder(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("등록할 프로젝트 폴더 선택 (여러 개 선택 가능)".into()),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = view.update(cx, |this, cx| {
                    let mut added = 0;
                    for path in paths {
                        added += this.register_path(path);
                    }
                    this.save();
                    this.status = format!("프로젝트 {added}개를 등록했습니다");
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn register_path(&mut self, root: PathBuf) -> usize {
        let detected = ProjectScanner::new(ScanOptions::default()).scan(&root);
        let paths: Vec<_> = if detected.is_empty() {
            vec![root]
        } else {
            detected.into_iter().map(|p| p.path).collect()
        };
        let mut added = 0;
        for path in paths {
            if self.config.projects.iter().any(|p| p.path == path) {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("project")
                .to_owned();
            self.config.projects.push(RegisteredProject {
                name,
                path,
                enabled: true,
            });
            added += 1;
        }
        added
    }
    fn remove_selected_projects(&mut self) {
        if self.selected_projects.is_empty() {
            self.status = "삭제할 프로젝트를 먼저 선택하세요".into();
            return;
        }
        let mut indices = self.selected_projects.iter().copied().collect::<Vec<_>>();
        indices.sort_unstable_by(|left, right| right.cmp(left));
        indices.retain(|index| *index < self.config.projects.len());
        if indices.is_empty() {
            self.selected_project = None;
            self.selected_projects.clear();
            self.status = "선택한 프로젝트를 찾을 수 없습니다".into();
            return;
        }
        let removed_count = indices.len();
        for index in indices {
            self.config.projects.remove(index);
        }
        self.selected_project = None;
        self.selected_projects.clear();
        self.dependencies.clear();
        self.vulnerabilities.clear();
        self.request_failures.clear();
        self.security_checked = false;
        self.git_status = None;
        self.git_diff.clear();
        self.git_diff_staged = false;
        self.git_unstaged_files.clear();
        self.git_staged_files.clear();
        self.selected_git_file = None;
        self.selected_dependencies.clear();
        self.collapsed_dependency_projects.clear();
        self.collapsed_security_projects.clear();
        self.upgrade_confirmation = false;
        self.save();
        self.status = format!("프로젝트 {removed_count}개 등록을 삭제했습니다 (폴더는 유지됨)");
    }
    fn toggle_all_projects(&mut self) {
        let project_count = self.config.projects.len();
        if project_count == 0 {
            self.status = "등록된 프로젝트가 없습니다".into();
            return;
        }
        let all_selected = self.selected_projects.len() == project_count
            && (0..project_count).all(|index| self.selected_projects.contains(&index));
        if all_selected {
            self.selected_projects.clear();
            self.selected_project = None;
            self.status = "모든 프로젝트 선택을 해제했습니다".into();
        } else {
            self.selected_projects = (0..project_count).collect();
            self.selected_project = Some(0);
            self.status = format!("프로젝트 {project_count}개를 모두 선택했습니다");
        }
    }
    fn scan_selected(&mut self) {
        if self.selected_projects.is_empty() {
            self.status = "먼저 프로젝트를 선택하세요".into();
            return;
        }
        let mut indices = self.selected_projects.iter().copied().collect::<Vec<_>>();
        indices.sort_unstable();
        let mut rows = Vec::new();
        let mut errors = Vec::new();
        for index in indices {
            let Some(project) = self.config.projects.get(index).cloned() else {
                continue;
            };
            let mut parsed = Vec::new();
            if project.path.join("package.json").exists() {
                match npm::parse_manifest(&project.path.join("package.json")) {
                    Ok(mut dependencies) => {
                        let package_lock = project.path.join("package-lock.json");
                        if package_lock.exists() {
                            if let Err(error) =
                                npm::apply_lock_versions(&package_lock, &mut dependencies)
                            {
                                errors
                                    .push(format!("{}: package-lock.json: {error}", project.name));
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
            if project.path.join("Cargo.toml").exists() && project.path.join("Cargo.lock").exists()
            {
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
                    Err(error) => {
                        errors.push(format!("{}: Cargo workspace: {error}", project.name))
                    }
                }
            }
            rows.extend(parsed.into_iter().map(
                |(crate_name, manifest_path, cargo_workspace, dependency)| DependencyRow {
                    project_index: index,
                    project_name: project.name.clone(),
                    crate_name,
                    manifest_path,
                    cargo_workspace,
                    dependency,
                    latest: None,
                },
            ));
        }
        self.dependencies = rows;
        self.collapsed_dependency_projects = self
            .dependencies
            .iter()
            .map(|row| row.project_index)
            .collect();
        self.selected_dependencies.clear();
        self.upgrade_confirmation = false;
        self.vulnerabilities.clear();
        self.request_failures.clear();
        self.security_checked = false;
        if self.selected_project.is_some() {
            self.load_git_changes();
        }
        self.status = if errors.is_empty() {
            format!(
                "프로젝트 {}개에서 의존성 {}개를 찾았습니다",
                self.selected_projects.len(),
                self.dependencies.len()
            )
        } else {
            format!(
                "의존성 {}개 · 분석 오류 {}건",
                self.dependencies.len(),
                errors.len()
            )
        };
    }
    fn check_network(&mut self, cx: &mut Context<Self>) {
        if self.dependencies.is_empty() {
            self.status = "먼저 의존성을 스캔하세요".into();
            return;
        }
        self.busy = true;
        self.status = "최신 버전과 취약점을 확인 중...".into();
        self.request_failures.clear();
        let rows = self.dependencies.clone();
        let audit_projects = self
            .selected_projects
            .iter()
            .filter_map(|index| self.config.projects.get(*index).cloned())
            .collect::<Vec<_>>();
        let task =
            cx.background_executor().spawn(async move {
                let worker_count = rows.len().min(8);
                let queue = Arc::new(Mutex::new(
                    rows.into_iter().enumerate().collect::<VecDeque<_>>(),
                ));
                let results = Arc::new(Mutex::new(Vec::new()));
                std::thread::scope(|scope| {
                    for _ in 0..worker_count {
                        let queue = Arc::clone(&queue);
                        let results = Arc::clone(&results);
                        scope.spawn(move || {
                            loop {
                                let next = queue
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .pop_front();
                                let Some((index, mut row)) = next else {
                                    break;
                                };
                                let mut failures = Vec::new();
                                match HttpRegistry::latest_blocking(
                                    row.dependency.ecosystem,
                                    &row.dependency.name,
                                ) {
                                    Ok(version) => row.latest = Some(version),
                                    Err(error) => failures.push(RequestFailure {
                                        project_name: row.project_name.clone(),
                                        crate_name: row.crate_name.clone(),
                                        dependency_name: row.dependency.name.clone(),
                                        request: "최신 버전 조회",
                                        message: error.to_string(),
                                    }),
                                }
                                let vulnerabilities = match osv::query_blocking(&row.dependency) {
                                    Ok(vulnerabilities) => vulnerabilities,
                                    Err(error) => {
                                        failures.push(RequestFailure {
                                            project_name: row.project_name.clone(),
                                            crate_name: row.crate_name.clone(),
                                            dependency_name: row.dependency.name.clone(),
                                            request: "OSV 취약점 조회",
                                            message: error.to_string(),
                                        });
                                        Vec::new()
                                    }
                                };
                                results
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .push((index, row, vulnerabilities, failures));
                            }
                        });
                    }
                });
                let mut results = {
                    let mut results = results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    std::mem::take(&mut *results)
                };
                results.sort_unstable_by_key(|(index, _, _, _)| *index);
                let mut rows = Vec::with_capacity(results.len());
                let mut found = Vec::new();
                let mut failures = Vec::new();
                for (_, row, vulnerabilities, mut request_failures) in results {
                    found.extend(vulnerabilities.into_iter().map(|vulnerability| {
                        SecurityFinding {
                            project_name: row.project_name.clone(),
                            crate_name: row.crate_name.clone(),
                            dependency_name: row.dependency.name.clone(),
                            vulnerability,
                        }
                    }));
                    rows.push(row);
                    failures.append(&mut request_failures);
                }
                for project in audit_projects {
                    let npm_manager = if project.path.join("pnpm-lock.yaml").exists() {
                        Some("pnpm")
                    } else if project.path.join("package-lock.json").exists() {
                        Some("npm")
                    } else {
                        None
                    };
                    if let Some(manager) = npm_manager {
                        match audit::npm(&project.path, manager) {
                            Ok(audit_findings) => {
                                found.extend(audit_findings.into_iter().map(|finding| {
                                    SecurityFinding {
                                        project_name: project.name.clone(),
                                        crate_name: None,
                                        dependency_name: finding.package_name,
                                        vulnerability: finding.vulnerability,
                                    }
                                }));
                            }
                            Err(error) => failures.push(RequestFailure {
                                project_name: project.name.clone(),
                                crate_name: None,
                                dependency_name: "프로젝트 전체".into(),
                                request: "npm audit",
                                message: error.to_string(),
                            }),
                        }
                    }
                    if project.path.join("Cargo.lock").exists() {
                        match audit::cargo(&project.path) {
                            Ok(audit_findings) => {
                                found.extend(audit_findings.into_iter().map(|finding| {
                                    SecurityFinding {
                                        project_name: project.name.clone(),
                                        crate_name: None,
                                        dependency_name: finding.package_name,
                                        vulnerability: finding.vulnerability,
                                    }
                                }));
                            }
                            Err(error) => failures.push(RequestFailure {
                                project_name: project.name.clone(),
                                crate_name: None,
                                dependency_name: "프로젝트 전체".into(),
                                request: "cargo audit",
                                message: error.to_string(),
                            }),
                        }
                    }
                }
                let mut seen = HashSet::new();
                found.retain(|finding| {
                    seen.insert((
                        finding.project_name.clone(),
                        finding.dependency_name.clone(),
                        finding.vulnerability.id.clone(),
                    ))
                });
                found.sort_by(|left, right| {
                    severity_rank(right.vulnerability.severity)
                        .cmp(&severity_rank(left.vulnerability.severity))
                });
                (rows, found, failures)
            });
        cx.spawn(async move |view, cx| {
            let (rows, found, failures) = task.await;
            let _ = view.update(cx, |this, cx| {
                this.dependencies = rows;
                this.vulnerabilities = found;
                this.request_failures = failures;
                this.security_checked = true;
                this.busy = false;
                this.config.settings.last_scan_unix_seconds = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_secs());
                let save_error = this.config.save(&this.config_path).err();
                this.status = format!(
                    "확인 완료: 취약점 {}개, 요청 실패 {}건",
                    this.vulnerabilities.len(),
                    this.request_failures.len()
                );
                if let Some(error) = save_error {
                    this.status
                        .push_str(&format!(" · 마지막 검사 시각 저장 실패: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn prepare_upgrade(&mut self) {
        if self.selected_dependencies.is_empty() {
            self.status = "업데이트할 라이브러리를 먼저 선택하세요".into();
            return;
        }
        self.upgrade_confirmation = true;
        self.status = format!(
            "선택한 {}개 라이브러리를 latest로 변경합니다. 실행 승인이 필요합니다.",
            self.selected_dependencies.len()
        );
    }
    fn toggle_hide_up_to_date(&mut self) {
        self.hide_up_to_date_dependencies = !self.hide_up_to_date_dependencies;
        if self.hide_up_to_date_dependencies {
            let hidden = self
                .dependencies
                .iter()
                .filter(|row| dependency_update_kind(row) == UpdateKind::UpToDate)
                .map(|row| {
                    dependency_selection_key(
                        row.project_index,
                        row.crate_name.as_deref(),
                        &row.dependency.name,
                    )
                })
                .collect::<Vec<_>>();
            for key in hidden {
                self.selected_dependencies.remove(&key);
            }
            self.upgrade_confirmation = false;
        }
    }
    fn execute_upgrade(&mut self, cx: &mut Context<Self>) {
        let selected_rows = self
            .dependencies
            .iter()
            .filter(|row| {
                self.selected_dependencies
                    .contains(&dependency_selection_key(
                        row.project_index,
                        row.crate_name.as_deref(),
                        &row.dependency.name,
                    ))
            })
            .collect::<Vec<_>>();
        let project_indices = selected_rows
            .iter()
            .map(|row| row.project_index)
            .collect::<HashSet<_>>();
        if project_indices.len() != 1 {
            self.status = "한 번에 한 프로젝트의 라이브러리만 업데이트할 수 있습니다".into();
            self.upgrade_confirmation = false;
            return;
        }
        let Some(project_index) = project_indices.into_iter().next() else {
            self.status = "업데이트할 라이브러리를 먼저 선택하세요".into();
            self.upgrade_confirmation = false;
            return;
        };
        if selected_rows.iter().any(|row| row.latest.is_none()) {
            self.status = "먼저 최신 버전 + OSV 검사를 실행하세요".into();
            self.upgrade_confirmation = false;
            return;
        }
        let project_path = self.config.projects[project_index].path.clone();
        match deppilot_core::git::status(&project_path) {
            Ok(status) if !status.is_clean() => {
                self.status =
                    "기존 변경 보호를 위해 Git 작업 트리가 깨끗할 때만 업데이트할 수 있습니다"
                        .into();
                self.upgrade_confirmation = false;
                return;
            }
            Err(error) => {
                self.status = format!("업데이트 전 Git 상태 확인 실패: {error}");
                self.upgrade_confirmation = false;
                return;
            }
            _ => {}
        }
        let selected = selected_rows
            .into_iter()
            .filter_map(|row| {
                row.latest.as_ref().map(|latest| SelectedUpdate {
                    name: row.dependency.name.clone(),
                    version: latest.clone(),
                    kind: row.dependency.kind,
                    ecosystem: row.dependency.ecosystem,
                    manifest_path: row.manifest_path.clone(),
                    cargo_workspace: row.cargo_workspace,
                })
            })
            .collect::<Vec<_>>();
        let has_npm_updates = selected
            .iter()
            .any(|update| update.ecosystem == Ecosystem::Npm);
        let manager = if !has_npm_updates {
            None
        } else if project_path.join("pnpm-lock.yaml").exists() {
            Some("pnpm")
        } else if project_path.join("package-lock.json").exists() {
            Some("npm")
        } else {
            self.status = "package-lock.json 또는 pnpm-lock.yaml을 찾지 못했습니다".into();
            self.upgrade_confirmation = false;
            return;
        };
        if selected
            .iter()
            .any(|update| update.ecosystem == Ecosystem::Cargo && update.manifest_path.is_none())
        {
            self.status = "Cargo.toml 경로를 확인할 수 없어 업데이트를 중단했습니다".into();
            self.upgrade_confirmation = false;
            return;
        }
        self.busy = true;
        self.upgrade_confirmation = false;
        self.status = "선택한 npm/Cargo 라이브러리를 업데이트 중...".into();
        let manager = manager.map(str::to_owned);
        let task = cx.background_executor().spawn(async move {
            if let Some(manager) = manager {
                execute_npm_updates(&manager, &project_path, &selected)?;
            }
            execute_cargo_updates(&selected)?;
            Ok::<(), String>(())
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.scan_selected();
                        this.status = "선택한 라이브러리 업데이트를 완료했습니다".into();
                    }
                    Err(error) => this.status = format!("업데이트 실패: {error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn button(label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
        let label = label.into();
        div()
            .id(label.clone())
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x2563eb))
            .hover(|s| s.bg(rgb(0x1d4ed8)))
            .cursor_pointer()
            .child(label)
    }
    fn nav(
        &self,
        page: Page,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(label)
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .when(self.page == page, |s| s.bg(rgb(0x1e293b)))
            .hover(|s| s.bg(rgb(0x1e293b)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                cx.notify();
            }))
    }
    fn dashboard(&self) -> gpui::Div {
        let update_summary =
            summarize_updates(self.dependencies.iter().map(dependency_update_kind));
        let updates = update_summary.total;
        let critical_vulnerabilities = self
            .vulnerabilities
            .iter()
            .filter(|finding| finding.vulnerability.severity == Severity::Critical)
            .count();
        let guidance = if self.busy {
            self.status.clone()
        } else if self.security_checked {
            format!(
                "최신 버전 및 보안 검사 완료 · 업데이트 가능 {updates}개 · 취약점 {}개 · 요청 실패 {}건",
                self.vulnerabilities.len(),
                self.request_failures.len()
            )
        } else if !self.dependencies.is_empty() {
            format!(
                "의존성 Scan 완료 · {}개를 찾았습니다. Dependencies에서 최신 버전 + OSV 검사를 실행하세요.",
                self.dependencies.len()
            )
        } else if self.selected_projects.is_empty() {
            "Projects에서 하나 이상의 프로젝트를 선택하세요.".into()
        } else {
            "선택한 프로젝트의 Scan을 실행하세요.".into()
        };
        let last_scan = self
            .config
            .settings
            .last_scan_unix_seconds
            .map(format_unix_timestamp)
            .unwrap_or_else(|| "아직 검사하지 않음".into());
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child("Dashboard"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .child(card("등록 프로젝트", self.config.projects.len()))
                    .child(card("의존성", self.dependencies.len()))
                    .child(update_summary_card(
                        updates,
                        update_summary.major,
                        update_summary.minor,
                        update_summary.patch,
                        update_summary.pre_release,
                    ))
                    .child(card("취약점", self.vulnerabilities.len()))
                    .child(card("Critical 취약점", critical_vulnerabilities)),
            )
            .child(div().text_color(rgb(0x94a3b8)).child(guidance))
            .child(
                div()
                    .text_color(rgb(0x94a3b8))
                    .child(format!("마지막 검사 시각: {last_scan}")),
            )
    }
    fn projects(&self, cx: &mut Context<Self>) -> gpui::Div {
        let all_selected = !self.config.projects.is_empty()
            && self.selected_projects.len() == self.config.projects.len()
            && (0..self.config.projects.len()).all(|index| self.selected_projects.contains(&index));
        let mut list = div().flex().flex_col().gap_2();
        for (index, project) in self.config.projects.iter().enumerate() {
            let selected = self.selected_projects.contains(&index);
            let bg = if selected {
                rgb(0x1e3a5f)
            } else {
                rgb(0x1e293b)
            };
            list = list.child(
                div()
                    .id(index)
                    .p_3()
                    .rounded_md()
                    .bg(bg)
                    .cursor_pointer()
                    .child(format!(
                        "{} {}",
                        if selected { "☑" } else { "☐" },
                        project.name
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(project.path.display().to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.selected_projects.remove(&index) {
                            if this.selected_project == Some(index) {
                                this.selected_project =
                                    this.selected_projects.iter().copied().min();
                            }
                        } else {
                            this.selected_projects.insert(index);
                            this.selected_project = Some(index);
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_2xl().child("Projects"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Self::button(if all_selected {
                                    "전체 선택 해제"
                                } else {
                                    "모든 프로젝트 선택"
                                })
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.toggle_all_projects();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Self::button("+ 폴더 등록").on_click(cx.listener(Self::add_folder)),
                            )
                            .child(
                                div()
                                    .id("remove-project")
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .bg(rgb(0xb91c1c))
                                    .hover(|style| style.bg(rgb(0x991b1b)))
                                    .cursor_pointer()
                                    .child("선택 등록 삭제")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remove_selected_projects();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(list)
            .child(
                Self::button("선택 프로젝트 Scan").on_click(cx.listener(|this, _, _, cx| {
                    this.scan_selected();
                    cx.notify();
                })),
            )
    }
    fn dependency_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1();
        let mut previous_project = None;
        let mut previous_crate: Option<(usize, String)> = None;
        for (row_index, row) in self.dependencies.iter().enumerate() {
            if previous_project != Some(row.project_index) {
                previous_project = Some(row.project_index);
                previous_crate = None;
                let project_index = row.project_index;
                let collapsed = self.collapsed_dependency_projects.contains(&project_index);
                let dependency_count = self
                    .dependencies
                    .iter()
                    .filter(|dependency| dependency.project_index == project_index)
                    .count();
                let mut major_count = 0;
                let mut minor_count = 0;
                let mut patch_count = 0;
                let mut pre_release_count = 0;
                for dependency in self
                    .dependencies
                    .iter()
                    .filter(|dependency| dependency.project_index == project_index)
                {
                    match dependency_update_kind(dependency) {
                        UpdateKind::Major => major_count += 1,
                        UpdateKind::Minor => minor_count += 1,
                        UpdateKind::Patch => patch_count += 1,
                        UpdateKind::PreRelease => pre_release_count += 1,
                        _ => {}
                    }
                }
                let update_summary = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(format!("전체 {dependency_count}"))
                    .when(major_count > 0, |summary| {
                        summary.child(update_count_badge("MAJOR", major_count, rgb(0xef4444)))
                    })
                    .when(minor_count > 0, |summary| {
                        summary.child(update_count_badge("MINOR", minor_count, rgb(0xf59e0b)))
                    })
                    .when(patch_count > 0, |summary| {
                        summary.child(update_count_badge("PATCH", patch_count, rgb(0x22c55e)))
                    })
                    .when(pre_release_count > 0, |summary| {
                        summary.child(update_count_badge("PRE", pre_release_count, rgb(0xa78bfa)))
                    });
                list = list.child(
                    div()
                        .id(("dependency-project", project_index))
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0x1e293b))
                        .text_color(rgb(0x93c5fd))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0x334155)))
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(format!(
                            "{} 프로젝트 · {}",
                            if collapsed { "▶" } else { "▼" },
                            row.project_name
                        ))
                        .child(update_summary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.collapsed_dependency_projects.remove(&project_index) {
                                this.collapsed_dependency_projects.insert(project_index);
                            }
                            cx.notify();
                        })),
                );
            }
            if self
                .collapsed_dependency_projects
                .contains(&row.project_index)
            {
                continue;
            }
            if self.hide_up_to_date_dependencies
                && dependency_update_kind(row) == UpdateKind::UpToDate
            {
                continue;
            }
            if let Some(crate_name) = &row.crate_name {
                let crate_key = (row.project_index, crate_name.clone());
                if previous_crate.as_ref() != Some(&crate_key) {
                    previous_crate = Some(crate_key);
                    list = list.child(
                        div()
                            .ml_3()
                            .mt_2()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x172033))
                            .text_color(rgb(0xc4b5fd))
                            .text_sm()
                            .child(format!("크레이트 · {crate_name}")),
                    );
                }
            }
            let name = row.dependency.name.clone();
            let selection_key =
                dependency_selection_key(row.project_index, row.crate_name.as_deref(), &name);
            let selected = self.selected_dependencies.contains(&selection_key);
            let current = row
                .dependency
                .current_version
                .as_deref()
                .unwrap_or("lock 없음");
            let latest = row.latest.as_deref().unwrap_or("확인 전");
            let update_kind = dependency_update_kind(row);
            let (mut background, badge) = match update_kind {
                UpdateKind::Major => (rgb(0x3f1d2e), Some(("MAJOR", rgb(0xef4444)))),
                UpdateKind::Minor => (rgb(0x332e16), Some(("MINOR", rgb(0xf59e0b)))),
                UpdateKind::Patch => (rgb(0x12352b), Some(("PATCH", rgb(0x22c55e)))),
                UpdateKind::PreRelease => (rgb(0x302557), Some(("PRE", rgb(0xa78bfa)))),
                _ => (rgb(0x0f172a), None),
            };
            if selected {
                background = rgb(0x1e3a5f);
            }
            let mut version = div().flex().items_center().gap_2();
            if let Some((label, color)) = badge {
                version = version.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(color)
                        .text_color(rgb(0xffffff))
                        .text_sm()
                        .child(label),
                );
            }
            version = version.child(format!("{current}  →  {latest}"));
            list = list.child(
                div()
                    .id(("dependency", row_index))
                    .flex()
                    .justify_between()
                    .items_center()
                    .p_3()
                    .bg(background)
                    .border_b_1()
                    .border_color(rgb(0x334155))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(if selected { "☑" } else { "☐" })
                            .child(format!(
                                "{} ({})",
                                row.dependency.name,
                                ecosystem(row.dependency.ecosystem)
                            )),
                    )
                    .child(version)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.selected_dependencies.remove(&selection_key) {
                            this.selected_dependencies.insert(selection_key.clone());
                        }
                        this.upgrade_confirmation = false;
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_2xl().child("Dependencies"))
                    .child(div().child(format!("{}개 선택", self.selected_dependencies.len())))
                    .child(
                        div()
                            .id("hide-up-to-date-dependencies")
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(if self.hide_up_to_date_dependencies {
                                rgb(0x1e3a5f)
                            } else {
                                rgb(0x1e293b)
                            })
                            .hover(|style| style.bg(rgb(0x334155)))
                            .cursor_pointer()
                            .child(format!(
                                "{} 최신 버전 숨기기",
                                if self.hide_up_to_date_dependencies {
                                    "☑"
                                } else {
                                    "☐"
                                }
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_hide_up_to_date();
                                cx.notify();
                            })),
                    )
                    .child(div().flex().gap_2().child(
                        Self::button(if self.busy { "처리 중..." } else { "최신 버전 + OSV 검사" })
                            .on_click(cx.listener(|this, _, _, cx| { if !this.busy { this.check_network(cx); cx.notify(); } })),
                    ).child(
                        Self::button("선택 항목 업데이트")
                            .on_click(cx.listener(|this, _, _, cx| { if !this.busy { this.prepare_upgrade(); cx.notify(); } })),
                    )),
            )
            .when(self.upgrade_confirmation, |content| content.child(
                div().p_3().rounded_md().bg(rgb(0x4c2f16)).flex().justify_between().items_center()
                    .child(format!("선택한 {}개 패키지를 latest로 업데이트합니다. package.json과 lockfile이 변경됩니다.", self.selected_dependencies.len()))
                    .child(Self::button("업데이트 실행 승인").on_click(cx.listener(|this, _, _, cx| { this.execute_upgrade(cx); cx.notify(); })))
            ))
            .child(list)
    }
    fn security(&self, cx: &mut Context<Self>) -> gpui::Div {
        let severity_count = |severity| {
            self.vulnerabilities
                .iter()
                .filter(|finding| finding.vulnerability.severity == severity)
                .count()
        };
        let severity_summary = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(security_severity_badge(
                Severity::Critical,
                severity_count(Severity::Critical),
            ))
            .child(security_severity_badge(
                Severity::High,
                severity_count(Severity::High),
            ))
            .child(security_severity_badge(
                Severity::Medium,
                severity_count(Severity::Medium),
            ))
            .child(security_severity_badge(
                Severity::Low,
                severity_count(Severity::Low),
            ))
            .child(security_severity_badge(
                Severity::Unknown,
                severity_count(Severity::Unknown),
            ));
        let mut project_names = Vec::new();
        for finding in &self.vulnerabilities {
            if !project_names.contains(&finding.project_name) {
                project_names.push(finding.project_name.clone());
            }
        }
        let mut findings = div().flex().flex_col().gap_3();
        for project_name in project_names {
            let project_findings = self
                .vulnerabilities
                .iter()
                .filter(|finding| finding.project_name == project_name)
                .collect::<Vec<_>>();
            let collapsed = self.collapsed_security_projects.contains(&project_name);
            let critical = project_findings
                .iter()
                .filter(|finding| finding.vulnerability.severity == Severity::Critical)
                .count();
            let high = project_findings
                .iter()
                .filter(|finding| finding.vulnerability.severity == Severity::High)
                .count();
            let header_project_name = project_name.clone();
            let mut project_group = div().flex().flex_col().gap_2().child(
                div()
                    .id(SharedString::from(format!(
                        "security-project-{project_name}"
                    )))
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x1e293b))
                    .cursor_pointer()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(format!(
                        "{} {}",
                        if collapsed { "▶" } else { "▼" },
                        project_name
                    ))
                    .child(format!(
                        "전체 {} · CRITICAL {} · HIGH {}",
                        project_findings.len(),
                        critical,
                        high
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this
                            .collapsed_security_projects
                            .remove(&header_project_name)
                        {
                            this.collapsed_security_projects
                                .insert(header_project_name.clone());
                        }
                        cx.notify();
                    })),
            );
            if !collapsed {
                for finding in project_findings {
                    project_group = project_group.child(security_finding_card(finding, cx));
                }
            }
            findings = findings.child(project_group);
        }
        let mut failures = div().flex().flex_col().gap_2();
        for failure in &self.request_failures {
            let location = failure.crate_name.as_ref().map_or_else(
                || failure.project_name.clone(),
                |crate_name| format!("{} / {crate_name}", failure.project_name),
            );
            failures = failures.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c2f16))
                    .child(format!(
                        "{} · {} · {}",
                        location, failure.dependency_name, failure.request
                    ))
                    .child(
                        div()
                            .mt_1()
                            .text_sm()
                            .text_color(rgb(0xfbbf24))
                            .child(failure.message.clone()),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child("Security"))
            .when(
                self.security_checked && !self.vulnerabilities.is_empty(),
                |content| content.child(severity_summary),
            )
            .child(if !self.security_checked {
                div().child("Dependencies에서 최신 버전 + OSV 검사를 실행하세요.")
            } else if self.vulnerabilities.is_empty() && self.request_failures.is_empty() {
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x12352b))
                    .child("검사가 완료되었으며 발견된 취약점이 없습니다.")
            } else if self.vulnerabilities.is_empty() {
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c2f16))
                    .child("성공한 검사에서는 취약점이 없지만, 확인하지 못한 항목이 있습니다.")
            } else {
                div().child(format!(
                    "취약점 {}개가 발견되었습니다.",
                    self.vulnerabilities.len()
                ))
            })
            .when(!self.vulnerabilities.is_empty(), |content| {
                content
                    .child(div().text_xl().child("취약점 결과"))
                    .child(findings)
            })
            .when(!self.request_failures.is_empty(), |content| {
                content
                    .child(
                        div()
                            .text_xl()
                            .child(format!("검사 실패 {}건", self.request_failures.len())),
                    )
                    .child(failures)
            })
    }
    fn load_git_changes(&mut self) {
        let Some(index) = self.selected_project else {
            self.status = "프로젝트를 먼저 선택하세요".into();
            return;
        };
        let project_path = self.config.projects[index].path.clone();
        let unstaged = deppilot_core::git::changed_files(&project_path, false);
        let staged = deppilot_core::git::changed_files(&project_path, true);
        let (Ok(unstaged), Ok(staged)) = (unstaged, staged) else {
            self.status = "Git 변경 파일 조회에 실패했습니다".into();
            return;
        };
        let previous_path = self.selected_git_file.take();
        let previous_staged = self.git_diff_staged;
        self.git_unstaged_files = unstaged;
        self.git_staged_files = staged;
        self.git_status = deppilot_core::git::status(&project_path).ok();
        let previous_exists = previous_path.as_ref().is_some_and(|path| {
            let files = if previous_staged {
                &self.git_staged_files
            } else {
                &self.git_unstaged_files
            };
            files.iter().any(|file| &file.path == path)
        });
        let (selection, selection_staged) = if previous_exists {
            (previous_path, previous_staged)
        } else if let Some(file) = self.git_unstaged_files.first() {
            (Some(file.path.clone()), false)
        } else if let Some(file) = self.git_staged_files.first() {
            (Some(file.path.clone()), true)
        } else {
            (None, false)
        };
        self.selected_git_file = selection.clone();
        self.git_diff_staged = selection_staged;
        self.git_diff = match selection {
            Some(path) => deppilot_core::git::diff_file(&project_path, &path, selection_staged)
                .unwrap_or_else(|error| format!("diff 조회 실패: {error}")),
            None => String::new(),
        };
        self.status = format!(
            "Changes {}개 · Staged {}개",
            self.git_unstaged_files.len(),
            self.git_staged_files.len()
        );
    }
    fn select_git_file(&mut self, path: String, staged: bool) {
        let Some(index) = self.selected_project else {
            return;
        };
        let project_path = &self.config.projects[index].path;
        self.git_diff = deppilot_core::git::diff_file(project_path, &path, staged)
            .unwrap_or_else(|error| format!("diff 조회 실패: {error}"));
        self.selected_git_file = Some(path);
        self.git_diff_staged = staged;
    }
    fn toggle_file_stage(&mut self, path: &str, staged: bool) {
        let Some(project_index) = self.selected_project else {
            self.status = "프로젝트를 먼저 선택하세요".into();
            return;
        };
        let project_path = self.config.projects[project_index].path.clone();
        let result = if staged {
            deppilot_core::git::unstage_file(&project_path, path)
        } else {
            deppilot_core::git::stage_file(&project_path, path)
        };
        match result {
            Ok(()) => {
                self.selected_git_file = Some(path.to_owned());
                self.git_diff_staged = !staged;
                self.load_git_changes();
                self.status = format!(
                    "{}: {path}",
                    if staged {
                        "Unstage 완료"
                    } else {
                        "Stage 완료"
                    }
                );
            }
            Err(error) => {
                self.status = format!("{} 실패: {error}", if staged { "Unstage" } else { "Stage" });
            }
        }
    }
    fn execute_commit(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.selected_project else {
            self.status = "프로젝트를 먼저 선택하세요".into();
            cx.notify();
            return;
        };
        let message = self.commit_input.read(cx).text().trim().to_owned();
        if message.is_empty() {
            self.status = "커밋 메시지를 입력하세요".into();
            cx.notify();
            return;
        }
        let project_path = self.config.projects[index].path.clone();
        match deppilot_core::git::commit(&project_path, &message) {
            Ok(summary) => {
                self.commit_input.update(cx, |input, cx| input.clear(cx));
                self.load_git_changes();
                self.status = format!("Commit 완료: {summary}");
            }
            Err(error) => self.status = format!("Commit 실패: {error}"),
        }
        cx.notify();
    }
    fn git(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (branch, entries) = match &self.git_status {
            Some(status) => (
                status.branch.clone(),
                if status.is_clean() {
                    "Working tree clean".into()
                } else {
                    status.entries.join("\n")
                },
            ),
            None => ("선택 없음".into(), "프로젝트를 선택하고 Scan하세요.".into()),
        };
        let mut unstaged_files = div().flex().flex_col().gap_1();
        for (index, file) in self.git_unstaged_files.iter().enumerate() {
            let path = file.path.clone();
            let action_path = path.clone();
            let selected = !self.git_diff_staged
                && self.selected_git_file.as_deref() == Some(file.path.as_str());
            let status_color = match file.status {
                'A' | '?' => rgb(0x22c55e),
                'D' => rgb(0xef4444),
                'R' => rgb(0xa78bfa),
                _ => rgb(0xf59e0b),
            };
            unstaged_files = unstaged_files.child(
                div()
                    .id(("git-file", index))
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |style| style.bg(rgb(0x1e3a5f)))
                    .hover(|style| style.bg(rgb(0x1e293b)))
                    .child(file.path.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(status_color)
                                    .child(file.status.to_string()),
                            )
                            .child(
                                div()
                                    .id(("git-stage-action", index))
                                    .w(px(24.))
                                    .h(px(24.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(0x334155))
                                    .hover(|style| style.bg(rgb(0x475569)))
                                    .text_color(rgb(0xffffff))
                                    .child("+")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_file_stage(&action_path, false);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_git_file(path.clone(), false);
                        cx.notify();
                    })),
            );
        }
        let mut staged_files = div().flex().flex_col().gap_1();
        for (index, file) in self.git_staged_files.iter().enumerate() {
            let path = file.path.clone();
            let action_path = path.clone();
            let selected = self.git_diff_staged
                && self.selected_git_file.as_deref() == Some(file.path.as_str());
            let status_color = match file.status {
                'A' => rgb(0x22c55e),
                'D' => rgb(0xef4444),
                'R' => rgb(0xa78bfa),
                _ => rgb(0xf59e0b),
            };
            staged_files = staged_files.child(
                div()
                    .id(("git-staged-file", index))
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |style| style.bg(rgb(0x1e3a5f)))
                    .hover(|style| style.bg(rgb(0x1e293b)))
                    .child(file.path.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(status_color)
                                    .child(file.status.to_string()),
                            )
                            .child(
                                div()
                                    .id(("git-unstage-action", index))
                                    .w(px(24.))
                                    .h(px(24.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(0x334155))
                                    .hover(|style| style.bg(rgb(0x475569)))
                                    .text_color(rgb(0xffffff))
                                    .child("−")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_file_stage(&action_path, true);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_git_file(path.clone(), true);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_2xl().child("Git Diff"))
                    .child(
                        Self::button("새로고침").on_click(cx.listener(|this, _, _, cx| {
                            this.load_git_changes();
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("commit-message-input")
                            .flex_1()
                            .child(self.commit_input.clone()),
                    )
                    .child(
                        Self::button("Commit").on_click(cx.listener(|this, _, _, cx| {
                            this.execute_commit(cx);
                        })),
                    ),
            )
            .child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x1e293b))
                    .child(format!("Branch: {branch}"))
                    .child(
                        div()
                            .mt_2()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(entries),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(280.))
                            .flex_none()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(0x111827))
                            .child(
                                div()
                                    .px_2()
                                    .py_2()
                                    .text_sm()
                                    .text_color(rgb(0x94a3b8))
                                    .child(format!(
                                        "CHANGES · {}개",
                                        self.git_unstaged_files.len()
                                    )),
                            )
                            .child(unstaged_files)
                            .child(
                                div()
                                    .mt_3()
                                    .px_2()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(rgb(0x334155))
                                    .text_sm()
                                    .text_color(rgb(0x94a3b8))
                                    .child(format!(
                                        "STAGED CHANGES · {}개",
                                        self.git_staged_files.len()
                                    )),
                            )
                            .child(staged_files),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(
                                div().mb_2().flex().child(
                                    div().text_sm().text_color(rgb(0x94a3b8)).child(
                                        self.selected_git_file
                                            .clone()
                                            .unwrap_or_else(|| "파일을 선택하세요".into()),
                                    ),
                                ),
                            )
                            .child(render_diff(&self.git_diff)),
                    ),
            )
    }
    fn settings(&self, cx: &mut Context<Self>) -> gpui::Div {
        let selected_interval = self.config.settings.scan_interval_seconds;
        let auto_scan_enabled = self.config.settings.auto_scan;
        let interval_button = |seconds: u64, label: &'static str| {
            div()
                .id(("auto-check-interval", seconds as usize))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if auto_scan_enabled && selected_interval == seconds {
                    rgb(0x1d4ed8)
                } else {
                    rgb(0x1e293b)
                })
                .hover(|style| style.bg(rgb(0x334155)))
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_auto_check_interval(seconds, cx);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child("Settings"))
            .child(format!(
                "최신 버전 + OSV 자동 검사: {}",
                if self.config.settings.auto_scan {
                    "켜짐"
                } else {
                    "꺼짐"
                }
            ))
            .child(format!(
                "현재 검사 간격: {}",
                if auto_scan_enabled {
                    interval_label(selected_interval)
                } else {
                    "사용 안 함".into()
                }
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("disable-auto-check")
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(if auto_scan_enabled {
                                rgb(0x1e293b)
                            } else {
                                rgb(0x1d4ed8)
                            })
                            .hover(|style| style.bg(rgb(0x334155)))
                            .cursor_pointer()
                            .child("X")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.disable_auto_check(cx);
                                cx.notify();
                            })),
                    )
                    .child(interval_button(600, "10분"))
                    .child(interval_button(1_200, "20분"))
                    .child(interval_button(1_800, "30분"))
                    .child(interval_button(2_400, "40분"))
                    .child(interval_button(3_000, "50분"))
                    .child(interval_button(3_600, "60분")),
            )
            .child("검사 시 활성화된 모든 등록 프로젝트를 다시 Scan합니다.")
            .child("프로젝트 목록은 등록 시 자동 저장됩니다.")
    }
}

impl Render for DepPilotView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.page {
            Page::Dashboard => self.dashboard(),
            Page::Projects => self.projects(cx),
            Page::Dependencies => self.dependency_page(cx),
            Page::Security => self.security(cx),
            Page::Git => self.git(cx),
            Page::Settings => self.settings(cx),
        };
        div()
            .size_full()
            .bg(rgb(0x0f172a))
            .text_color(rgb(0xe2e8f0))
            .flex()
            .child(
                div()
                    .w(px(210.))
                    .h_full()
                    .p_4()
                    .bg(rgb(0x111827))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_2xl().mb_4().child("DepPilot"))
                    .child(self.nav(Page::Dashboard, "Dashboard", cx))
                    .child(self.nav(Page::Projects, "Projects", cx))
                    .child(self.nav(Page::Dependencies, "Dependencies", cx))
                    .child(self.nav(Page::Security, "Security", cx))
                    .child(self.nav(Page::Git, "Git", cx))
                    .child(self.nav(Page::Settings, "Settings", cx)),
            )
            .child(
                div()
                    .id("content-scroll")
                    .flex_1()
                    .h_full()
                    .p_6()
                    .overflow_y_scroll()
                    .child(content)
                    .child(
                        div()
                            .mt_6()
                            .pt_3()
                            .border_t_1()
                            .border_color(rgb(0x334155))
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(self.status.clone()),
                    ),
            )
    }
}
fn card(label: &str, value: usize) -> gpui::Div {
    div()
        .w(px(180.))
        .p_4()
        .rounded_lg()
        .bg(rgb(0x1e293b))
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child(label.to_owned()),
        )
        .child(div().text_2xl().mt_2().child(value.to_string()))
}
fn update_summary_card(
    total: usize,
    major: usize,
    minor: usize,
    patch: usize,
    pre_release: usize,
) -> gpui::Div {
    div()
        .w(px(280.))
        .p_4()
        .rounded_lg()
        .bg(rgb(0x1e293b))
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child("업데이트 가능"),
        )
        .child(div().text_2xl().mt_2().child(total.to_string()))
        .child(
            div()
                .mt_2()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(update_count_badge("MAJOR", major, rgb(0xef4444)))
                .child(update_count_badge("MINOR", minor, rgb(0xf59e0b)))
                .child(update_count_badge("PATCH", patch, rgb(0x22c55e)))
                .when(pre_release > 0, |summary| {
                    summary.child(update_count_badge("PRE", pre_release, rgb(0xa78bfa)))
                }),
        )
}
fn interval_label(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}초")
    } else {
        format!("{}분", seconds / 60)
    }
}
#[allow(clippy::arithmetic_side_effects)]
fn format_unix_timestamp(seconds: u64) -> String {
    let Ok(seconds) = i64::try_from(seconds) else {
        return "알 수 없음".into();
    };
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let hour = seconds_of_day / 3_600;
    let minute = seconds_of_day % 3_600 / 60;
    let second = seconds_of_day % 60;

    let shifted_days = days + 719_468;
    let era = if shifted_days >= 0 {
        shifted_days
    } else {
        shifted_days - 146_096
    } / 146_097;
    let day_of_era = shifted_days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = month_position + if month_position < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}
fn ecosystem(value: Ecosystem) -> &'static str {
    match value {
        Ecosystem::Npm => "npm",
        Ecosystem::Cargo => "Cargo",
    }
}
fn render_diff(diff: &str) -> gpui::Stateful<gpui::Div> {
    let mut viewer = div()
        .id("git-diff-viewer")
        .overflow_x_scroll()
        .p_3()
        .rounded_md()
        .bg(rgb(0x0b1220))
        .text_sm();
    if diff.is_empty() {
        return viewer.child(
            div()
                .text_color(rgb(0x94a3b8))
                .child("표시할 diff가 없습니다."),
        );
    }
    const MAX_LINES: usize = 5_000;
    let line_count = diff.lines().count();
    for line in diff.lines().take(MAX_LINES) {
        let color = if line.starts_with("@@") {
            rgb(0x67e8f9)
        } else if line.starts_with('+') && !line.starts_with("+++") {
            rgb(0x86efac)
        } else if line.starts_with('-') && !line.starts_with("---") {
            rgb(0xfca5a5)
        } else if line.starts_with("diff ")
            || line.starts_with("index ")
            || line.starts_with("---")
            || line.starts_with("+++")
        {
            rgb(0x93c5fd)
        } else {
            rgb(0xcbd5e1)
        };
        viewer = viewer.child(
            div()
                .text_color(color)
                .whitespace_nowrap()
                .child(if line.is_empty() { " " } else { line }.to_owned()),
        );
    }
    if line_count > MAX_LINES {
        viewer = viewer.child(
            div()
                .mt_2()
                .text_color(rgb(0xfbbf24))
                .child(format!("diff가 너무 커서 {MAX_LINES}줄까지만 표시합니다.")),
        );
    }
    viewer
}
fn dependency_update_kind(row: &DependencyRow) -> UpdateKind {
    match (
        row.dependency.current_version.as_deref(),
        row.latest.as_deref(),
    ) {
        (Some(current), Some(latest)) => classify_update(current, latest),
        _ => UpdateKind::Unknown,
    }
}
fn dependency_selection_key(
    project_index: usize,
    crate_name: Option<&str>,
    dependency_name: &str,
) -> String {
    format!(
        "{project_index}:{}:{dependency_name}",
        crate_name.unwrap_or("package.json")
    )
}
fn update_count_badge(label: &'static str, count: usize, color: gpui::Rgba) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(color)
        .text_color(rgb(0xffffff))
        .text_sm()
        .child(format!("{label} {count}"))
}
fn severity_rank(severity: Severity) -> u8 {
    match severity {
        Severity::Critical => 4,
        Severity::High => 3,
        Severity::Medium => 2,
        Severity::Low => 1,
        Severity::Unknown => 0,
    }
}

fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Critical => "CRITICAL",
        Severity::High => "HIGH",
        Severity::Medium => "MEDIUM",
        Severity::Low => "LOW",
        Severity::Unknown => "UNKNOWN",
    }
}

fn severity_color(severity: Severity) -> gpui::Rgba {
    match severity {
        Severity::Critical => rgb(0x991b1b),
        Severity::High => rgb(0xef4444),
        Severity::Medium => rgb(0xf59e0b),
        Severity::Low => rgb(0x3b82f6),
        Severity::Unknown => rgb(0x64748b),
    }
}

fn security_severity_badge(severity: Severity, count: usize) -> gpui::Div {
    div()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(severity_color(severity))
        .text_color(rgb(0xffffff))
        .child(format!("{} {count}", severity_label(severity)))
}

fn security_finding_card(finding: &SecurityFinding, cx: &mut Context<DepPilotView>) -> gpui::Div {
    let vulnerability = &finding.vulnerability;
    let location = finding.crate_name.as_ref().map_or_else(
        || finding.dependency_name.clone(),
        |crate_name| format!("{crate_name} · {}", finding.dependency_name),
    );
    let aliases = if vulnerability.aliases.is_empty() {
        "별칭 없음".to_owned()
    } else {
        vulnerability.aliases.join(", ")
    };
    let mut card = div()
        .p_3()
        .rounded_md()
        .bg(rgb(0x3f1d2e))
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(location)
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(severity_color(vulnerability.severity))
                        .child(severity_label(vulnerability.severity)),
                ),
        )
        .child(div().mt_2().child(vulnerability.id.clone()))
        .child(
            div().text_sm().child(
                vulnerability
                    .summary
                    .clone()
                    .unwrap_or_else(|| "설명 없음".into()),
            ),
        )
        .child(div().mt_2().text_sm().child(format!("별칭: {aliases}")));
    if !vulnerability.fixed_versions.is_empty() {
        card = card.child(div().text_sm().child(format!(
            "수정 버전: {}",
            vulnerability.fixed_versions.join(", ")
        )));
    }
    if let Some(url) = vulnerability
        .advisory_url
        .as_ref()
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
    {
        let open_url = url.clone();
        card = card.child(
            div()
                .id(SharedString::from(format!(
                    "advisory-link-{}",
                    vulnerability.id
                )))
                .mt_1()
                .text_sm()
                .text_color(rgb(0x60a5fa))
                .cursor_pointer()
                .child(format!("공지 열기: {url}"))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&open_url))),
        );
    } else {
        card = card.child(div().text_sm().child("공지 링크 없음"));
    }
    card
}

fn execute_npm_updates(
    manager: &str,
    project_path: &Path,
    updates: &[SelectedUpdate],
) -> Result<(), String> {
    let executable = if cfg!(windows) {
        format!("{manager}.cmd")
    } else {
        manager.to_owned()
    };
    for development in [false, true] {
        let packages = updates
            .iter()
            .filter(|update| update.ecosystem == Ecosystem::Npm)
            .filter(|update| (update.kind == DependencyKind::Development) == development)
            .map(|update| format!("{}@{}", update.name, update.version))
            .collect::<Vec<_>>();
        if packages.is_empty() {
            continue;
        }
        let mut command = Command::new(&executable);
        command.current_dir(project_path);
        command.arg(if manager == "pnpm" { "add" } else { "install" });
        if development {
            command.arg("-D");
        }
        command.args(&packages);
        run_update_command(command, &format!("{manager} {}", packages.join(" ")))?;
    }
    Ok(())
}

fn execute_cargo_updates(updates: &[SelectedUpdate]) -> Result<(), String> {
    for update in updates
        .iter()
        .filter(|update| update.ecosystem == Ecosystem::Cargo)
    {
        let Some(manifest_path) = &update.manifest_path else {
            return Err(format!("{}의 Cargo.toml 경로가 없습니다", update.name));
        };
        let package = format!("{}@{}", update.name, update.version);
        if update.cargo_workspace {
            update_workspace_dependency(manifest_path, &update.name, &update.version)?;
            let mut command = Command::new("cargo");
            command
                .arg("update")
                .arg("-p")
                .arg(&update.name)
                .arg("--precise")
                .arg(&update.version)
                .arg("--manifest-path")
                .arg(manifest_path);
            run_update_command(command, &format!("cargo update -p {}", update.name))?;
            continue;
        }
        let mut command = Command::new("cargo");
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
        run_update_command(command, &format!("cargo add {package}"))?;
    }
    Ok(())
}

fn update_workspace_dependency(
    manifest_path: &Path,
    dependency_name: &str,
    version: &str,
) -> Result<(), String> {
    use toml_edit::{DocumentMut, Item, Value};

    let source = std::fs::read_to_string(manifest_path)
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
    std::fs::write(manifest_path, document.to_string())
        .map_err(|error| format!("{} 저장 실패: {error}", manifest_path.display()))
}

fn run_update_command(mut command: Command, description: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("{description}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{description}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}
pub fn open(cx: &mut App) {
    commit_input::bind_keys(cx);
    cx.open_window(Default::default(), |_, cx| cx.new(DepPilotView::new))
        .expect("DepPilot 창을 열지 못했습니다");
    cx.activate(true);
}
