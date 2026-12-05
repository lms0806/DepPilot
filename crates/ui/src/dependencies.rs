use super::*;
use deppilot_integrations::transaction;
use std::process::Command;

impl DepPilotView {
    pub(super) fn check_network(&mut self, cx: &mut Context<Self>) {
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
                thread::scope(|scope| {
                    for _ in 0..worker_count {
                        let queue = Arc::clone(&queue);
                        let results = Arc::clone(&results);
                        scope.spawn(move || {
                            loop {
                                let next = queue
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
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
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .push((index, row, vulnerabilities, failures));
                            }
                        });
                    }
                });
                let mut results = {
                    let mut results = results.lock().unwrap_or_else(PoisonError::into_inner);
                    take(&mut *results)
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
    pub(super) fn prepare_upgrade(&mut self) {
        if self.selected_dependencies.is_empty() {
            self.status = "업데이트할 라이브러리를 먼저 선택하세요".into();
            return;
        }
        self.upgrade_confirmation = true;
        self.status = format!(
            "선택한 {}개 라이브러리를 확인된 최신 버전으로 변경합니다. 실행 승인이 필요합니다.",
            self.selected_dependencies.len()
        );
    }
    pub(super) fn toggle_hide_up_to_date(&mut self) {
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
    pub(super) fn execute_upgrade(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let mut indices = self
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
            .map(|row| row.project_index)
            .collect::<Vec<_>>();
        indices.sort_unstable();
        indices.dedup();
        if indices.is_empty() {
            self.status = "업데이트할 라이브러리를 먼저 선택하세요".into();
            return;
        }
        let mut plans = Vec::new();
        for index in indices {
            let Some(plan) = self.prepare_project_upgrade(index) else {
                if let Some(project) = self.config.projects.get(index) {
                    self.status = format!("{}: {}", project.name, self.status);
                }
                return;
            };
            plans.push(plan);
        }
        self.busy = true;
        self.upgrade_errors.clear();
        self.upgrade_confirmation = false;
        self.status = format!("프로젝트 {}개 업데이트 시작...", plans.len());
        let cancel = Arc::new(AtomicBool::new(false));
        self.validation_cancel = Some(Arc::clone(&cancel));
        self.validation_progress = Some(ValidationProgress {
            project_name: "업데이트 트랜잭션".into(),
            command_label: "업데이트 및 검증".into(),
        });
        cx.spawn(async move |view, cx| {
            let mut succeeded = Vec::new();
            let mut errors = Vec::new();
            let mut validation_results = Vec::new();
            for plan in plans {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let index = plan.index;
                let project = plan.project.clone();
                let name = project.name.clone();
                let _ = view.update(cx, |this, cx| {
                    this.status = format!("업데이트 중: {name}");
                    cx.notify();
                });
                let command_cancel = Arc::clone(&cancel);
                let task = cx.background_executor().spawn(async move {
                    let mut validation_result = ProjectValidationResult {
                        project_name: plan.project.name.clone(),
                        project_path: plan.project.path.clone(),
                        commands: Vec::new(),
                        error: None,
                    };
                    let result = transaction::run(&plan.protected_paths, || {
                        if command_cancel.load(Ordering::Relaxed) {
                            return Err("업데이트를 중단했습니다".into());
                        }
                        if let Some(manager) = &plan.manager {
                            execute_npm_updates(manager, &plan.project.path, &plan.updates)?;
                        }
                        execute_cargo_updates(&plan.updates)?;
                        let commands = validation::detect_commands(&plan.project.path)
                            .map_err(|error| error.to_string())?;
                        if commands.is_empty() {
                            return Err("실행 가능한 검증 명령이 없습니다".into());
                        }
                        for command in commands {
                            if command_cancel.load(Ordering::Relaxed) {
                                return Err("업데이트 검증을 중단했습니다".into());
                            }
                            let checked = validation::run_command(
                                &plan.project.path,
                                &command,
                                &command_cancel,
                            )
                            .map_err(|error| error.to_string())?;
                            let success = checked.success;
                            validation_result.commands.push(checked);
                            if !success {
                                return Err(format!("{} 검증 실패 또는 취소", command.label));
                            }
                        }
                        if command_cancel.load(Ordering::Relaxed) {
                            return Err("업데이트 검증을 중단했습니다".into());
                        }
                        Ok(())
                    });
                    if let Err(error) = &result {
                        validation_result.error = Some(error.clone());
                    }
                    (result, validation_result)
                });
                let (result, validation_result) = task.await;
                validation_results.push(validation_result);
                let _ = view.update(cx, |this, cx| {
                    this.rescan_updated_project(index);
                    cx.notify();
                });
                match result {
                    Ok(()) => succeeded.push(project),
                    Err(error) => errors.push(format!("{name}: {error}")),
                }
            }
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                this.upgrade_errors = errors;
                this.validation_results = validation_results;
                this.validation_cancel = None;
                this.validation_progress = None;
                this.status = format!(
                    "업데이트·검증 완료: 성공 {}개, 실패 {}개{}",
                    succeeded.len(),
                    this.upgrade_errors.len(),
                    if cancel.load(Ordering::Relaxed) {
                        " · 중단 요청됨"
                    } else {
                        ""
                    }
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn prepare_project_upgrade(&mut self, project_index: usize) -> Option<ProjectUpgradePlan> {
        let selected_rows = self
            .dependencies
            .iter()
            .filter(|row| {
                row.project_index == project_index
                    && self
                        .selected_dependencies
                        .contains(&dependency_selection_key(
                            row.project_index,
                            row.crate_name.as_deref(),
                            &row.dependency.name,
                        ))
            })
            .collect::<Vec<_>>();
        if selected_rows.iter().any(|row| row.latest.is_none()) {
            self.status = "먼저 최신 버전 + OSV 검사를 실행하세요".into();
            self.upgrade_confirmation = false;
            return None;
        }
        let Some(project) = self.config.projects.get(project_index).cloned() else {
            self.status = "선택한 프로젝트를 찾을 수 없습니다".into();
            self.upgrade_confirmation = false;
            return None;
        };
        let project_path = project.path.clone();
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
            return None;
        };
        if selected
            .iter()
            .any(|update| update.ecosystem == Ecosystem::Cargo && update.manifest_path.is_none())
        {
            self.status = "Cargo.toml 경로를 확인할 수 없어 업데이트를 중단했습니다".into();
            self.upgrade_confirmation = false;
            return None;
        }
        let mut protected_paths = selected
            .iter()
            .filter_map(|update| update.manifest_path.clone())
            .collect::<Vec<_>>();
        if has_npm_updates {
            protected_paths.push(project_path.join("package.json"));
            protected_paths.push(project_path.join("npm-shrinkwrap.json"));
            if let Some(manager) = manager {
                protected_paths.push(project_path.join(if manager == "pnpm" {
                    "pnpm-lock.yaml"
                } else {
                    "package-lock.json"
                }));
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
                self.status =
                    "업데이트할 manifest 또는 lock 파일에 기존 변경이 있어 중단했습니다".into();
                self.upgrade_confirmation = false;
                return None;
            }
            Err(error) => {
                self.status = format!("업데이트 대상 파일의 Git 상태 확인 실패: {error}");
                self.upgrade_confirmation = false;
                return None;
            }
            Ok(false) => {}
        }
        Some(ProjectUpgradePlan {
            index: project_index,
            project,
            manager: manager.map(str::to_owned),
            updates: selected,
            protected_paths,
        })
    }
}

impl DepPilotView {
    fn dependency_list(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1();
        let mut previous_root: Option<String> = None;
        let mut previous_project = None;
        let mut previous_crate: Option<(usize, String)> = None;
        for (row_index, row) in self.dependencies.iter().enumerate() {
            if previous_project != Some(row.project_index) {
                previous_project = Some(row.project_index);
                previous_crate = None;
                let project_index = row.project_index;
                let root_name = self
                    .config
                    .projects
                    .get(project_index)
                    .map_or(row.project_name.as_str(), project_root_name);
                if previous_root.as_deref() != Some(root_name) {
                    previous_root = Some(root_name.to_owned());
                    list = list.child(
                        div()
                            .mt_4()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0x0f172a))
                            .border_l_4()
                            .border_color(rgb(0x3b82f6))
                            .text_color(rgb(0xe2e8f0))
                            .child(root_name.to_string()),
                    );
                }
                let collapsed = self.collapsed_dependency_projects.contains(&project_index);
                let dependency_count = self
                    .dependencies
                    .iter()
                    .filter(|dependency| dependency.project_index == project_index)
                    .count();
                let mut major_count: usize = 0;
                let mut minor_count: usize = 0;
                let mut patch_count: usize = 0;
                let mut pre_release_count: usize = 0;
                for dependency in self
                    .dependencies
                    .iter()
                    .filter(|dependency| dependency.project_index == project_index)
                {
                    match dependency_update_kind(dependency) {
                        UpdateKind::Major => major_count = major_count.saturating_add(1),
                        UpdateKind::Minor => minor_count = minor_count.saturating_add(1),
                        UpdateKind::Patch => patch_count = patch_count.saturating_add(1),
                        UpdateKind::PreRelease => {
                            pre_release_count = pre_release_count.saturating_add(1);
                        }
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
                        .ml_3()
                        .mt_2()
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
                            "{} {}",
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
        list
    }

    pub(super) fn dependency_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let list = self.dependency_list(cx);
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
                    .child(format!("선택한 {}개 패키지를 프로젝트별로 업데이트하고 검증합니다. 실패·취소 시 manifest와 lock 파일을 복원합니다. 빌드 산출물과 스크립트 부수 효과는 복원하지 않습니다.", self.selected_dependencies.len()))
                    .child(Self::button("업데이트 실행 승인").on_click(cx.listener(|this, _, _, cx| { this.execute_upgrade(cx); cx.notify(); })))
            ))
            .children(self.upgrade_errors.iter().map(|error| div().p_3().rounded_md().bg(rgb(0x4c2f16)).child(format!("업데이트 실패 · {error}"))))
            .child(list)
    }
}

pub(super) fn dependency_update_kind(row: &DependencyRow) -> UpdateKind {
    match (
        row.dependency.current_version.as_deref(),
        row.latest.as_deref(),
    ) {
        (Some(current), Some(latest)) => classify_update(current, latest),
        _ => UpdateKind::Unknown,
    }
}
pub(super) fn dependency_selection_key(
    project_index: usize,
    crate_name: Option<&str>,
    dependency_name: &str,
) -> String {
    format!(
        "{project_index}:{}:{dependency_name}",
        crate_name.unwrap_or("package.json")
    )
}
pub(super) fn update_count_badge(
    label: &'static str,
    count: usize,
    color: gpui::Rgba,
) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(color)
        .text_color(rgb(0xffffff))
        .text_sm()
        .child(format!("{label} {count}"))
}

pub(super) fn execute_npm_updates(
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
            .map(|update| npm::update_spec(&update.name, &update.version))
            .collect::<Vec<_>>();
        if packages.is_empty() {
            continue;
        }
        let mut command = hidden_command(&executable);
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

pub(super) fn execute_cargo_updates(updates: &[SelectedUpdate]) -> Result<(), String> {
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
            let mut command = hidden_command("cargo");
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
        run_update_command(command, &format!("cargo add {package}"))?;
    }
    Ok(())
}

pub(super) fn update_workspace_dependency(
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

pub(super) fn run_update_command(mut command: Command, description: &str) -> Result<(), String> {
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
