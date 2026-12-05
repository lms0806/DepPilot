#![cfg_attr(test, allow(dead_code_pub_in_binary))]

use deppilot_core::{
    Dependency, DependencyKind, Ecosystem, ProjectScanner, ScanOptions, Severity, UpdateKind,
    Vulnerability, classify_update,
    git::{self, ChangedFile, GitStatus},
    process::hidden_command,
    summarize_updates,
};
use deppilot_integrations::{
    audit, cargo, npm, osv,
    registry::HttpRegistry,
    validation::{self, ProjectValidationResult},
};
use deppilot_storage::config::{AppConfig, RegisteredProject, default_config_path};
use gpui::{
    App, Context, Entity, IntoElement, PathPromptOptions, Render, SharedString, Window, div,
    prelude::*, px, rgb,
};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    mem::take,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod commit_input;
mod dashboard;
mod dependencies;
mod git_view;
mod projects;
mod security;
mod settings;

use commit_input::CommitInput;
use dashboard::*;
use dependencies::*;
use security::*;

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

struct ProjectUpgradePlan {
    index: usize,
    project: RegisteredProject,
    manager: Option<String>,
    updates: Vec<SelectedUpdate>,
    protected_paths: Vec<PathBuf>,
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

#[derive(Clone)]
struct ValidationProgress {
    project_name: String,
    command_label: String,
}

fn project_root_name(project: &RegisteredProject) -> &str {
    project
        .detected_from
        .as_deref()
        .unwrap_or(project.name.as_str())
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
    git_status: Option<GitStatus>,
    git_diff: String,
    git_diff_staged: bool,
    git_unstaged_files: Vec<ChangedFile>,
    git_staged_files: Vec<ChangedFile>,
    selected_git_file: Option<String>,
    status: String,
    busy: bool,
    selected_dependencies: HashSet<String>,
    collapsed_dependency_projects: HashSet<usize>,
    collapsed_security_projects: HashSet<String>,
    expanded_vulnerabilities: HashSet<String>,
    security_text_selection: Option<(String, usize, usize)>,
    security_text_dragging: bool,
    security_text_focus: gpui::FocusHandle,
    hide_up_to_date_dependencies: bool,
    upgrade_confirmation: bool,
    upgrade_errors: Vec<String>,
    commit_input: Entity<CommitInput>,
    auto_check_generation: u64,
    validation_results: Vec<ProjectValidationResult>,
    collapsed_validation_projects: HashSet<PathBuf>,
    validation_progress: Option<ValidationProgress>,
    validation_cancel: Option<Arc<AtomicBool>>,
}

impl DepPilotView {
    fn new(cx: &mut Context<Self>) -> Self {
        let config_path = default_config_path().unwrap_or_else(|_| PathBuf::from("config.json"));
        let (mut config, status) = match AppConfig::load(&config_path) {
            Ok(c) => (c, "준비됨".into()),
            Err(e) => (AppConfig::default(), format!("설정 로드 실패: {e}")),
        };
        for project in &mut config.projects {
            if project.detected_from.is_some() {
                continue;
            }
            let Ok(repository_root) = git::repository_root(&project.path) else {
                continue;
            };
            if repository_root == project.path {
                continue;
            }
            project.detected_from = repository_root
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned);
        }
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
            expanded_vulnerabilities: HashSet::new(),
            security_text_selection: None,
            security_text_dragging: false,
            security_text_focus: cx.focus_handle(),
            hide_up_to_date_dependencies: false,
            upgrade_confirmation: false,
            upgrade_errors: Vec::new(),
            commit_input: cx.new(CommitInput::new),
            auto_check_generation: 0,
            validation_results: Vec::new(),
            collapsed_validation_projects: HashSet::new(),
            validation_progress: None,
            validation_cancel: None,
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
pub fn open(cx: &mut App) {
    commit_input::bind_keys(cx);
    cx.open_window(Default::default(), |_, cx| cx.new(DepPilotView::new))
        .expect("DepPilot 창을 열지 못했습니다");
    cx.activate(true);
}
