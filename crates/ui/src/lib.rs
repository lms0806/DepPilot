#![cfg_attr(test, allow(dead_code_pub_in_binary))]

use deppilot_core::{
    Ecosystem, ProjectScanner, ScanOptions, Severity, UpdateKind, classify_update,
    git::{self, ChangedFile, GitStatus},
    summarize_updates,
};
use deppilot_services::{
    models::{
        DependencyIdentity, DependencyRow, ProjectUpgradePlan, RequestFailure, ScanCheck,
        ScanStatus, SecurityFinding,
    },
    scan,
    security::SecurityScanService,
    update::{UpdateExecutor, UpdatePlanner},
    update_target::UpdateTarget,
    validation::{ProjectValidationResult, ValidationRunner},
};
use deppilot_storage::config::{AppConfig, RegisteredProject, default_config_path, new_project_id};
use gpui::{
    App, Context, Entity, IntoElement, ListAlignment, ListState, PathPromptOptions, Render,
    SharedString, Window, div, prelude::*, px, rgb,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod operation;
use operation::{OperationController, OperationKind, ValidationProgress};

mod commit_input;
mod dashboard;
mod dependencies;
mod dependency_list;
use dependency_list::DependencyListRow;
mod git_view;
mod i18n;
mod update_targets;
use deppilot_storage::config::Language;
mod projects;
mod security;
mod settings;
mod ssh_projects;
use deppilot_services::ssh::RemoteDirectory;
use deppilot_storage::config::SshProject;

use commit_input::CommitInput;
use dashboard::*;
use dependencies::*;
use security::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Dashboard,
    Projects,
    Sessions,
    Dependencies,
    Security,
    Git,
    Settings,
}

fn project_root_name(project: &RegisteredProject) -> &str {
    project
        .detected_from
        .as_deref()
        .unwrap_or(project.name.as_str())
}
fn project_root_key(project: &RegisteredProject) -> (bool, &str) {
    if let Some(source) = &project.ssh {
        (true, source.root_group.as_deref().unwrap_or(&project.id))
    } else {
        (false, project_root_name(project))
    }
}

pub struct DepPilotView {
    page: Page,
    config: AppConfig,
    config_path: PathBuf,
    selected_project: Option<usize>,
    ssh_host_input: Entity<CommitInput>,
    ssh_name_input: Entity<CommitInput>,
    ssh_port_input: Entity<CommitInput>,
    ssh_user_input: Entity<CommitInput>,
    ssh_key_input: Entity<CommitInput>,
    ssh_path_input: Entity<CommitInput>,
    ssh_connected: Option<SshProject>,
    ssh_browser: Option<RemoteDirectory>,
    selected_projects: HashSet<usize>,
    dependencies: Vec<DependencyRow>,
    dependency_list_rows: Vec<DependencyListRow>,
    dependency_list_dirty: bool,
    dependency_list_state: ListState,
    scanned_project_ids: HashSet<String>,
    vulnerabilities: Vec<SecurityFinding>,
    request_failures: Vec<RequestFailure>,
    security_checked: bool,
    scan_checks: Vec<ScanCheck>,
    git_status: Option<GitStatus>,
    git_diff: String,
    git_diff_staged: bool,
    git_unstaged_files: Vec<ChangedFile>,
    git_staged_files: Vec<ChangedFile>,
    selected_git_file: Option<String>,
    pending_git_discard: Option<(String, String)>,
    status: String,
    scan_warnings: Vec<deppilot_core::ScanWarning>,
    operation: OperationController,
    selected_dependencies: HashSet<DependencyIdentity>,
    update_target: UpdateTarget,
    target_version_input: Entity<CommitInput>,
    prepared_upgrade_plans: Vec<ProjectUpgradePlan>,
    prepared_exact_version: String,
    collapsed_dependency_projects: HashSet<usize>,
    collapsed_security_projects: HashSet<String>,
    expanded_vulnerabilities: HashSet<String>,
    dependency_path_result: Option<(String, Result<String, String>)>,
    security_text_selection: Option<(String, usize, usize)>,
    security_text_dragging: bool,
    security_text_focus: gpui::FocusHandle,
    hide_up_to_date_dependencies: bool,
    upgrade_errors: Vec<String>,
    commit_input: Entity<CommitInput>,
    auto_check_generation: u64,
    validation_results: Vec<ProjectValidationResult>,
    collapsed_validation_projects: HashSet<PathBuf>,
}

impl DepPilotView {
    fn new(cx: &mut Context<Self>) -> Self {
        let config_path = default_config_path().unwrap_or_else(|_| PathBuf::from("config.json"));
        let (config, status) = match AppConfig::load(&config_path) {
            Ok(c) => (c, "준비됨".into()),
            Err(e) => (AppConfig::default(), format!("설정 로드 실패: {e}")),
        };
        Self::with_config(config, config_path, status, cx)
    }

    fn with_config(
        config: AppConfig,
        config_path: PathBuf,
        status: String,
        cx: &mut Context<Self>,
    ) -> Self {
        i18n::set_korean(config.settings.language == Language::Korean);
        let selected_projects = config
            .projects
            .iter()
            .enumerate()
            .filter_map(|(index, project)| {
                config
                    .selected_project_ids
                    .contains(&project.id)
                    .then_some(index)
            })
            .collect::<HashSet<_>>();
        let selected_project = config
            .projects
            .iter()
            .enumerate()
            .find_map(|(index, project)| {
                (config.active_project_id.as_ref() == Some(&project.id)).then_some(index)
            })
            .or_else(|| selected_projects.iter().copied().min());
        let mut view = Self {
            page: Page::Dashboard,
            config,
            config_path,
            selected_project,
            ssh_host_input: cx
                .new(|cx| CommitInput::with_placeholder("server.example.com or 192.168.1.10", cx)),
            ssh_path_input: cx.new(|cx| CommitInput::with_placeholder("/srv/project", cx)),
            ssh_connected: None,
            ssh_browser: None,
            ssh_name_input: cx.new(|cx| CommitInput::with_placeholder("Production server", cx)),
            ssh_port_input: cx.new(|cx| CommitInput::with_placeholder("22", cx)),
            ssh_user_input: cx.new(|cx| CommitInput::with_placeholder("deploy", cx)),
            ssh_key_input: cx.new(|cx| CommitInput::with_placeholder("Private-key file path", cx)),
            selected_projects,
            dependencies: vec![],
            dependency_list_rows: Vec::new(),
            dependency_list_dirty: true,
            dependency_list_state: ListState::new(0, ListAlignment::Top, px(160.)),
            scanned_project_ids: HashSet::new(),
            vulnerabilities: vec![],
            request_failures: vec![],
            security_checked: false,
            scan_checks: Vec::new(),
            git_status: None,
            git_diff: String::new(),
            git_diff_staged: false,
            git_unstaged_files: Vec::new(),
            git_staged_files: Vec::new(),
            selected_git_file: None,
            pending_git_discard: None,
            status,
            scan_warnings: Vec::new(),
            operation: OperationController::default(),
            selected_dependencies: HashSet::new(),
            update_target: UpdateTarget::default(),
            target_version_input: cx
                .new(|cx| CommitInput::with_placeholder("목표 버전 (예: 1.2.3)", cx)),
            prepared_upgrade_plans: Vec::new(),
            prepared_exact_version: String::new(),
            collapsed_dependency_projects: HashSet::new(),
            collapsed_security_projects: HashSet::new(),
            expanded_vulnerabilities: HashSet::new(),
            dependency_path_result: None,
            security_text_selection: None,
            security_text_dragging: false,
            security_text_focus: cx.focus_handle(),
            hide_up_to_date_dependencies: false,
            upgrade_errors: Vec::new(),
            commit_input: cx.new(CommitInput::new),
            auto_check_generation: 0,
            validation_results: Vec::new(),
            collapsed_validation_projects: HashSet::new(),
        };
        if !view.selected_projects.is_empty() {
            view.start_dependency_scan(view.config.settings.check_on_startup, cx);
        }
        view.restart_auto_check(cx);
        view.load_project_roots(cx);
        view
    }
    fn load_project_roots(&self, cx: &mut Context<Self>) {
        let projects = self.config.projects.clone();
        let task = cx.background_executor().spawn(async move {
            projects
                .into_iter()
                .filter_map(|project| {
                    if project.ssh.is_some() || project.detected_from.is_some() {
                        return None;
                    }
                    let root = git::repository_root(&project.path).ok()?;
                    if root == project.path {
                        return None;
                    }
                    let name = root.file_name()?.to_str()?.to_owned();
                    Some((project.id, project.path, name))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |view, cx| {
            let roots = task.await;
            let _ = view.update(cx, |this, cx| {
                for (id, path, name) in roots {
                    if let Some(project) = this.config.projects.iter_mut().find(|project| {
                        project.id == id && project.path == path && project.detected_from.is_none()
                    }) {
                        project.detected_from = Some(name);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn track_task_progress(&self, receiver: Receiver<String>, cx: &mut Context<Self>) {
        let operation_id = self.operation.id();
        cx.spawn(async move |view, cx| {
            loop {
                let mut latest = None;
                loop {
                    match receiver.try_recv() {
                        Ok(label) => latest = Some(label),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                if let Some(label) = latest
                    && view
                        .update(cx, |this, cx| {
                            if this.operation.is_current(operation_id) {
                                this.status = label;
                                cx.notify();
                            }
                        })
                        .is_err()
                {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }
    fn save(&mut self) {
        self.status = match self.config.save(&self.config_path) {
            Ok(()) => "설정을 저장했습니다".into(),
            Err(e) => format!("설정 저장 실패: {e}"),
        };
    }
    fn start_operation(&mut self, kind: OperationKind) -> bool {
        if !self.operation.start(kind) {
            return false;
        }
        // Error banners belong to the completed update, not subsequent work.
        self.upgrade_errors.clear();
        true
    }
    fn save_project_selection(&mut self) {
        self.git_status = None;
        self.git_diff.clear();
        self.git_unstaged_files.clear();
        self.git_staged_files.clear();
        self.selected_git_file = None;
        self.config.selected_project_ids = self
            .selected_projects
            .iter()
            .filter_map(|index| {
                self.config
                    .projects
                    .get(*index)
                    .map(|project| project.id.clone())
            })
            .collect();
        self.config.active_project_id = self
            .selected_project
            .and_then(|index| self.config.projects.get(index))
            .map(|project| project.id.clone());
        if let Err(error) = self.config.save(&self.config_path) {
            self.status = format!("선택 상태 저장 실패: {error}");
        }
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
                if !this.operation.is_busy() {
                    this.run_auto_check(cx);
                }
                this.restart_auto_check(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn run_auto_check(&mut self, cx: &mut Context<Self>) {
        if self.operation.is_busy() {
            return;
        }
        let indices = self
            .config
            .projects
            .iter()
            .enumerate()
            .filter_map(|(index, project)| {
                (project.enabled && self.selected_projects.contains(&index)).then_some(index)
            })
            .collect::<Vec<_>>();
        if indices.is_empty() {
            self.status = "자동 검사 대기: 선택한 활성 프로젝트가 없습니다".into();
            return;
        }
        self.start_dependency_scan_for(indices, true, cx);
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
}

impl Render for DepPilotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.page {
            Page::Dashboard => self.dashboard(),
            Page::Projects => self.projects(cx),
            Page::Sessions => self.sessions(cx),
            Page::Dependencies => self.dependency_page(cx),
            Page::Security => self.security(window.viewport_size().height, cx),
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
                    .child(div().text_2xl().mt_2().child("DepPilot"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x64748b))
                            .mb_4()
                            .child("PROJECT WORKSPACE"),
                    )
                    .child(self.nav(Page::Dashboard, "개요", cx))
                    .child(self.nav(Page::Projects, "프로젝트", cx))
                    .child(self.nav(Page::Sessions, "세션", cx))
                    .child(self.nav(Page::Dependencies, "라이브러리", cx))
                    .child(self.nav(Page::Security, "보안", cx))
                    .child(self.nav(Page::Git, "Git", cx))
                    .child(self.nav(Page::Settings, "설정", cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("content-scroll")
                            .flex_1()
                            .min_h_0()
                            .p_6()
                            .when(self.page == Page::Dependencies, |content| {
                                content.overflow_hidden()
                            })
                            .when(self.page != Page::Dependencies, |content| {
                                content.overflow_y_scroll()
                            })
                            .child(content),
                    )
                    .child(
                        div()
                            .px_6()
                            .py_3()
                            .bg(rgb(0x111827))
                            .border_t_1()
                            .border_color(rgb(0x334155))
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(format!(
                                "{}  {}",
                                if self.operation.is_busy() {
                                    if self.config.settings.language == Language::Korean {
                                        "◌ 작업 진행 중 ·"
                                    } else {
                                        "◌ Working ·"
                                    }
                                } else {
                                    "●"
                                },
                                i18n::status(&self.status)
                            )),
                    ),
            )
    }
}
pub fn open(cx: &mut App) {
    use gpui::{Bounds, WindowBounds, WindowOptions, size};
    use std::ops::Mul;
    commit_input::bind_keys(cx);
    let display = cx.primary_display();
    let window_bounds = display.as_ref().map(|display| {
        let screen = display.bounds();
        // Logical pixels account for display scaling; leave room for OS chrome.
        let initial_size = size(
            screen.size.width.mul(0.85).min(px(1280.)),
            screen.size.height.mul(0.80).min(px(800.)),
        );
        WindowBounds::Windowed(Bounds::centered_at(screen.center(), initial_size))
    });
    let options = WindowOptions {
        window_bounds,
        display_id: display.map(|display| display.id()),
        ..Default::default()
    };
    cx.open_window(options, |_, cx| cx.new(DepPilotView::new))
        .detach_and_log_err(cx);
    cx.activate(true);
}
