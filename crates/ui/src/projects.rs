use super::*;
use deppilot_services::remote_validation;

impl DepPilotView {
    /// All project mutations must be serialized with background operations.
    fn block_project_changes(&mut self) -> bool {
        if !self.work.operation.is_busy() {
            return false;
        }
        self.status = "작업 진행 중에는 프로젝트 등록·삭제·선택·Scan을 변경할 수 없습니다".into();
        true
    }

    pub(super) fn add_folder(
        &mut self,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_project_changes() {
            cx.notify();
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("등록할 프로젝트 폴더 선택 (여러 개 선택 가능)".into()),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let options = view.update(cx, |this, cx| {
                    if this.block_project_changes() {
                        cx.notify();
                        return None;
                    }
                    if !this.start_operation(OperationKind::FolderDiscovery) {
                        return None;
                    }
                    this.status = "폴더 탐색 진행 중...".into();
                    cx.notify();
                    Some(ScanOptions {
                        same_file_system: this.config.settings.same_file_system,
                        ..ScanOptions::default()
                    })
                });
                let Ok(Some(options)) = options else {
                    return;
                };
                let task = cx.background_executor().spawn(async move {
                    let scanner = ProjectScanner::new(options);
                    paths
                        .into_iter()
                        .map(|path| {
                            let report = scanner.scan_with_report(&path);
                            (path, report)
                        })
                        .collect::<Vec<_>>()
                });
                let reports = task.await;
                let _ = view.update(cx, |this, cx| {
                    this.work.operation.finish();
                    let mut added: usize = 0;
                    this.scan_warnings.clear();
                    for (path, report) in reports {
                        added = added.saturating_add(this.register_report(&path, report));
                    }
                    this.save();
                    this.status = format!("프로젝트 {added}개를 등록했습니다");
                    if !this.scan_warnings.is_empty() {
                        this.status
                            .push_str(&format!(" · 폴더 탐색 오류 {}건", this.scan_warnings.len()));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn register_report(&mut self, root: &Path, report: deppilot_core::ScanReport) -> usize {
        let had_warnings = !report.warnings.is_empty();
        self.scan_warnings.extend(report.warnings);
        let detected = report.projects;
        let detected_from = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let paths: Vec<_> = if detected.is_empty() && !had_warnings {
            vec![root.to_path_buf()]
        } else {
            detected.into_iter().map(|p| p.path).collect()
        };
        let mut added: usize = 0;
        for path in paths {
            if self.config.projects.iter().any(|p| p.path == path) {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("project")
                .to_owned();
            self.dependency_list_dirty = true;
            self.config.projects.push(RegisteredProject {
                ssh: None,
                id: new_project_id(),
                name,
                detected_from: (path != root).then(|| detected_from.clone()).flatten(),
                path,
                enabled: true,
            });
            added = added.saturating_add(1);
        }
        added
    }
    pub(super) fn remove_selected_projects(&mut self) {
        if self.block_project_changes() {
            return;
        }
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
        self.dependency_list_dirty = true;
        self.dependencies.clear();
        self.vulnerabilities.clear();
        self.request_failures.clear();
        self.scan_checks.clear();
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
        self.work.validation_results.clear();
        self.collapsed_validation_projects.clear();
        self.work.operation.dismiss_confirmation();
        self.save();
        self.status = format!("프로젝트 {removed_count}개 등록을 삭제했습니다 (폴더는 유지됨)");
    }
    pub(super) fn toggle_all_projects(&mut self) {
        if self.block_project_changes() {
            return;
        }
        let indices = self
            .config
            .projects
            .iter()
            .enumerate()
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let project_count = indices.len();
        if project_count == 0 {
            self.status = "등록된 프로젝트가 없습니다".into();
            return;
        }
        let all_selected = indices
            .iter()
            .all(|index| self.selected_projects.contains(index));
        if all_selected {
            self.selected_projects
                .retain(|index| !indices.contains(index));
            self.selected_project = self.selected_projects.iter().copied().min();
            self.status = "모든 프로젝트 선택을 해제했습니다".into();
        } else {
            self.selected_project = indices.first().copied();
            self.selected_projects.extend(indices);
            self.status = format!("프로젝트 {project_count}개를 모두 선택했습니다");
        }
        self.save_project_selection();
    }
    pub(super) fn scan_selected(&mut self, cx: &mut Context<Self>) {
        self.start_dependency_scan(false, cx);
    }

    pub(super) fn start_dependency_scan(&mut self, check_network: bool, cx: &mut Context<Self>) {
        if self.block_project_changes() {
            return;
        }
        if self.selected_projects.is_empty() {
            self.status = "먼저 프로젝트를 선택하세요".into();
            return;
        }
        let mut indices = self.selected_projects.iter().copied().collect::<Vec<_>>();
        indices.sort_unstable();
        self.start_dependency_scan_for(indices, check_network, cx);
    }

    pub(super) fn start_dependency_scan_for(
        &mut self,
        indices: Vec<usize>,
        check_network: bool,
        cx: &mut Context<Self>,
    ) {
        if self.block_project_changes() {
            return;
        }
        let projects = indices
            .into_iter()
            .filter_map(|index| {
                self.config
                    .projects
                    .get(index)
                    .cloned()
                    .map(|project| (index, project))
            })
            .collect::<Vec<_>>();
        if !self.start_operation(OperationKind::DependencyScan) {
            return;
        }
        self.status = format!("의존성 Scan 시작: 프로젝트 {}개", projects.len());
        cx.notify();
        cx.spawn(async move |view, cx| {
            let audit_projects = projects
                .iter()
                .map(|(_, project)| project.clone())
                .collect();
            let scanned_ids = projects
                .iter()
                .map(|(_, project)| project.id.clone())
                .collect();
            let total = projects.len();
            let mut rows = Vec::new();
            let mut errors = Vec::new();
            for (position, (index, project)) in projects.into_iter().enumerate() {
                if view
                    .update(cx, |this, cx| {
                        this.status = format!(
                            "의존성 Scan 진행 중: {}/{} · {}",
                            position.saturating_add(1),
                            total,
                            project.name
                        );
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                let task = cx
                    .background_executor()
                    .spawn(async move { scan::project_dependencies(index, &project) });
                let (mut project_rows, mut project_errors) = task.await;
                rows.append(&mut project_rows);
                errors.append(&mut project_errors);
            }
            let _ = view.update(cx, |this, cx| {
                this.apply_dependency_scan(rows, &errors);
                this.scanned_project_ids = scanned_ids;
                this.work.operation.finish();
                if check_network {
                    if this.dependencies.is_empty() {
                        if errors.is_empty() {
                            this.status = "자동 검사 완료: 확인할 의존성이 없습니다".into();
                        }
                    } else {
                        this.check_network_for(audit_projects, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_dependency_scan(&mut self, rows: Vec<DependencyRow>, errors: &[String]) {
        self.dependency_list_dirty = true;
        self.dependencies = rows;
        self.collapsed_dependency_projects = self
            .dependencies
            .iter()
            .map(|row| row.project_index)
            .collect();
        self.selected_dependencies.clear();
        self.work.operation.dismiss_confirmation();
        self.vulnerabilities.clear();
        self.request_failures.clear();
        self.scan_checks.clear();
        self.security_checked = false;
        self.git_status = None;
        self.git_diff.clear();
        self.git_unstaged_files.clear();
        self.git_staged_files.clear();
        self.selected_git_file = None;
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
    pub(super) fn apply_updated_project_scan(
        &mut self,
        project: &RegisteredProject,
        mut rows: Vec<DependencyRow>,
        errors: &[String],
    ) {
        let Some(project_index) = registered_project_index(&self.config.projects, project) else {
            return;
        };
        let previous_latest = self
            .dependencies
            .iter()
            .filter(|row| row.project_index == project_index)
            .map(|row| (row.identity(), row.latest.clone()))
            .collect::<Vec<_>>();
        for row in &mut rows {
            row.project_index = project_index;
            row.latest = previous_latest
                .iter()
                .find(|(identity, _)| identity == &row.identity())
                .and_then(|(_, latest)| latest.clone());
        }
        self.dependencies
            .retain(|row| row.project_index != project_index);
        self.dependency_list_dirty = true;
        self.dependencies.extend(rows);
        let project_id = self
            .config
            .projects
            .get(project_index)
            .map(|project| project.id.as_str());
        if let Some(project_id) = project_id {
            self.selected_dependencies
                .retain(|selection| selection.project_id != project_id);
            self.vulnerabilities
                .retain(|finding| finding.project_id != project_id);
            self.request_failures
                .retain(|failure| failure.project_id != project_id);
            self.scan_checks
                .retain(|check| check.project_id != project_id);
        }
        self.collapsed_dependency_projects.insert(project_index);
        self.work.operation.dismiss_confirmation();
        if self.selected_project == Some(project_index) {
            self.git_status = None;
            self.git_diff.clear();
            self.git_unstaged_files.clear();
            self.git_staged_files.clear();
            self.selected_git_file = None;
        }
        self.status = if errors.is_empty() {
            "업데이트한 프로젝트의 의존성만 다시 읽었습니다".into()
        } else {
            format!("업데이트한 프로젝트 재분석 오류 {}건", errors.len())
        };
    }
    pub(super) fn validate_selected_projects(&mut self, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        let mut indices = self.selected_projects.iter().copied().collect::<Vec<_>>();
        indices.sort_unstable();
        let projects = indices
            .into_iter()
            .filter_map(|index| self.config.projects.get(index).cloned())
            .collect::<Vec<_>>();
        if projects.is_empty() {
            self.status = "검증할 프로젝트를 먼저 선택하세요".into();
            return;
        }
        self.start_project_validation(projects, cx);
    }
    pub(super) fn start_project_validation(
        &mut self,
        projects: Vec<RegisteredProject>,
        cx: &mut Context<Self>,
    ) {
        if self.work.operation.is_busy() {
            return;
        }
        if !self.start_operation(OperationKind::Validation) {
            return;
        }
        self.status = format!("선택한 프로젝트 {}개의 검증을 실행 중...", projects.len());
        let Some(cancel) = self.work.operation.cancel_token() else {
            return;
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let mut results = Vec::new();
            for project in projects {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let (progress_tx, progress_rx) = mpsc::channel();
                let _ = view.update(cx, |this, cx| {
                    this.track_validation_progress(project.name.clone(), progress_rx, cx);
                });
                let command_cancel = Arc::clone(&cancel);
                let task = executor.spawn(async move {
                    if project.ssh.is_some() {
                        return remote_validation::run(&project, &command_cancel, false, |label| {
                            let _ = progress_tx.send(label.to_owned());
                        });
                    }
                    ValidationRunner::run(
                        &project.name,
                        &project.path,
                        &command_cancel,
                        false,
                        |label| {
                            let _ = progress_tx.send(label.to_owned());
                        },
                    )
                });
                results.push(task.await);
            }
            let was_cancelled = cancel.load(Ordering::Relaxed);
            let _ = view.update(cx, |this, cx| {
                let succeeded = results.iter().filter(|result| result.succeeded()).count();
                let total = results.len();
                this.collapsed_validation_projects = results
                    .iter()
                    .map(|result| result.project_path.clone())
                    .collect();
                this.work.validation_results = results;
                this.work.operation.finish();
                this.status = if was_cancelled {
                    "프로젝트 검증을 중단했습니다".into()
                } else {
                    format!(
                        "프로젝트 검증 완료: 성공 {succeeded}개, 실패 {}개",
                        total.saturating_sub(succeeded)
                    )
                };
                cx.notify();
            });
        })
        .detach();
    }
    /// Bridge service progress into GPUI; service code has no dependency on the UI runtime.
    pub(super) fn track_validation_progress(
        &self,
        project_name: String,
        receiver: Receiver<String>,
        cx: &mut Context<Self>,
    ) {
        let operation_id = self.work.operation.id();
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
                if let Some(command_label) = latest {
                    let _ = view.update(cx, |this, cx| {
                        if !this.work.operation.is_current(operation_id) {
                            return;
                        }
                        this.status = format!("검증 실행 중: {project_name} · {command_label}");
                        this.work.operation.set_progress(
                            operation_id,
                            ValidationProgress {
                                project_name: project_name.clone(),
                                command_label,
                            },
                        );
                        cx.notify();
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }
    pub(super) fn cancel_validation(&mut self) {
        if !self.work.operation.request_cancel() {
            return;
        }
        self.status = "현재 검증 프로세스에 중단을 요청했습니다".into();
    }
    pub(super) fn toggle_validation_result(&mut self, project_path: &Path) {
        if !self.collapsed_validation_projects.remove(project_path) {
            self.collapsed_validation_projects
                .insert(project_path.to_path_buf());
        }
    }
}

impl DepPilotView {
    pub(super) fn project_list(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_2();
        let mut previous_root = None;
        let mut projects = self.config.projects.iter().enumerate().collect::<Vec<_>>();
        projects.sort_by_key(|(_, project)| project_root_key(project));
        for (index, project) in projects {
            let root_name = project_root_name(project);
            let root_key = project_root_key(project);
            if previous_root != Some(root_key) {
                previous_root = Some(root_key);
                let project_count = self
                    .config
                    .projects
                    .iter()
                    .filter(|candidate| project_root_key(candidate) == root_key)
                    .count();
                list = list.child(
                    div()
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0x0f172a))
                        .border_l_4()
                        .border_color(rgb(0x3b82f6))
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(root_name.to_string())
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x94a3b8))
                                .child(i18n::text(format!("프로젝트 {project_count}개"))),
                        ),
                );
            }
            let selected = self.selected_projects.contains(&index);
            list = list.child(
                div()
                    .id(index)
                    .ml_3()
                    .p_3()
                    .rounded_md()
                    .bg(if selected {
                        rgb(0x1e3a5f)
                    } else {
                        rgb(0x1e293b)
                    })
                    .when(!self.work.operation.is_busy(), |control| {
                        control.cursor_pointer()
                    })
                    .when(self.work.operation.is_busy(), |control| {
                        control.cursor_default()
                    })
                    .child(i18n::text(format!(
                        "{} {}",
                        if selected { "☑" } else { "☐" },
                        project.name
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.block_project_changes() {
                            cx.notify();
                            return;
                        }
                        if this.selected_projects.remove(&index) {
                            if this.selected_project == Some(index) {
                                this.selected_project =
                                    this.selected_projects.iter().copied().min();
                            }
                        } else {
                            this.selected_projects.insert(index);
                            this.selected_project = Some(index);
                        }
                        this.save_project_selection();
                        cx.notify();
                    })),
            );
        }
        list
    }

    fn validation_result_card(
        &self,
        project_index: usize,
        project: &ProjectValidationResult,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let collapsed = self
            .collapsed_validation_projects
            .contains(&project.project_path);
        let toggle_path = project.project_path.clone();
        let mut command_results = div().flex().flex_col().gap_2();
        for (command_index, command) in project.commands.iter().enumerate() {
            command_results = command_results.child(
                div()
                    .id((
                        "validation-command",
                        project_index
                            .saturating_mul(100)
                            .saturating_add(command_index),
                    ))
                    .p_3()
                    .rounded_md()
                    .bg(if command.success {
                        rgb(0x12352b)
                    } else {
                        rgb(0x4c1d1d)
                    })
                    .child(i18n::text(format!(
                        "{} {}",
                        if command.cancelled {
                            "■"
                        } else if command.success {
                            "✓"
                        } else {
                            "✕"
                        },
                        command.label
                    )))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(i18n::diagnostic(&command.command)),
                    )
                    .when(!command.output.is_empty(), |content| {
                        content.child(
                            div()
                                .mt_2()
                                .text_sm()
                                .child(i18n::diagnostic(&command.output)),
                        )
                    }),
            );
        }
        if let Some(error) = &project.error {
            command_results = command_results.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c1d1d))
                    .child(i18n::diagnostic(error)),
            );
        }
        let project_result = div().flex().flex_col().gap_2().child(
            div()
                .id(("validation-project", project_index))
                .p_3()
                .rounded_md()
                .bg(rgb(0x1e293b))
                .cursor_pointer()
                .flex()
                .justify_between()
                .items_center()
                .child(i18n::text(format!(
                    "{} {} · {}",
                    if collapsed { "▶" } else { "▼" },
                    project.project_name,
                    if project.succeeded() {
                        "성공"
                    } else {
                        "실패"
                    }
                )))
                .child(i18n::text(format!("명령 {}개", project.commands.len())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_validation_result(&toggle_path);
                    cx.notify();
                })),
        );
        if collapsed {
            project_result
        } else {
            project_result.child(command_results)
        }
    }

    pub(super) fn projects(&self, cx: &mut Context<Self>) -> gpui::Div {
        let local_indices = self
            .config
            .projects
            .iter()
            .enumerate()
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let selected_count = local_indices
            .iter()
            .filter(|index| self.selected_projects.contains(index))
            .count();
        let all_selected = !local_indices.is_empty() && selected_count == local_indices.len();
        let list = self.project_list(cx);
        let mut validation_results = div().flex().flex_col().gap_3();
        for (project_index, project) in self.work.validation_results.iter().enumerate() {
            validation_results =
                validation_results.child(self.validation_result_card(project_index, project, cx));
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
                    .flex_wrap().gap_3()
                    .child(div().flex().flex_col().gap_1()
                        .child(div().text_2xl().child(i18n::text("프로젝트")))
                        .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(format!("등록 {}개 · 선택 {}개", local_indices.len(), selected_count)))))
                    .child(
                        div()
                            .flex()
                            .gap_2().flex_wrap()
                            .child(
                                Self::button_enabled(if all_selected {
                                    "전체 선택 해제"
                                } else {
                                    "모든 프로젝트 선택"
                                },!self.work.operation.is_busy() && !self.config.projects.is_empty())
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.toggle_all_projects();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Self::button_enabled("+ 폴더 등록", !self.work.operation.is_busy()).on_click(cx.listener(Self::add_folder)),
                            )
                            .child(
                                Self::button_enabled("선택 등록 삭제",!self.work.operation.is_busy() && !self.selected_projects.is_empty())
                                    .id("remove-project")
                                    .text_color(rgb(0xfca5a5))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remove_selected_projects();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(self.work.operation.is_busy(), |content| {
                content.child(
                    div().text_sm().text_color(rgb(0xfbbf24)).child(i18n::text("작업 완료 또는 중단 처리 후 프로젝트 등록·삭제·선택·Scan을 변경할 수 있습니다.")),
                )
            })
            .when(self.ssh_connected.is_some(), |content| content.child(self.ssh_folder_browser(cx)))
            .child(list)
            .when(!self.scan_warnings.is_empty(), |content| {
                content.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0x4c1d1d))
                        .child(i18n::text("일부 폴더를 읽지 못했습니다. 접근 권한과 경로를 확인한 뒤 폴더를 다시 등록하세요."))
                        .children(self.scan_warnings.iter().map(|warning| {
                            div().mt_2().text_sm().child(i18n::diagnostic(i18n::text(format!(
                                "{}: {}", warning.path.display(), warning.message
                            ))))
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Self::button_enabled("선택 프로젝트 Scan", !self.work.operation.is_busy() && !self.selected_projects.is_empty()).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.scan_selected(cx);
                            cx.notify();
                        },
                    )))
                    .child(
                        Self::button_enabled(if self.work.operation.can_cancel() {
                            "검증 실행 중..."
                        } else if self.work.operation.is_busy() {
                            "작업 진행중..."
                        } else {
                            "선택 프로젝트 검증"
                        },!self.work.operation.is_busy() && !self.selected_projects.is_empty())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.validate_selected_projects(cx);
                            cx.notify();
                        })),
                    ),
            )
            .when(
                self.work.operation.progress().is_some() || !self.work.validation_results.is_empty(),
                |content| content.child(div().text_2xl().child(i18n::text("검증 결과"))),
            )
            .when_some(self.work.operation.progress().cloned(), |content, progress| {
                content.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0x1e3a5f))
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(i18n::text(format!(
                            "검증 실행 중: {} · {}",
                            progress.project_name, progress.command_label
                        )))
                        .child(
                            div()
                                .id("cancel-validation")
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xb91c1c))
                                .hover(|style| style.bg(rgb(0x991b1b)))
                                .cursor_pointer()
                                .child(i18n::text("검증 중단"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_validation();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!self.work.validation_results.is_empty(), |content| {
                content.child(validation_results)
            })
    }
}

// A completed update must never rescan a different registration at an old index.
fn registered_project_index(
    projects: &[RegisteredProject],
    completed: &RegisteredProject,
) -> Option<usize> {
    projects
        .iter()
        .position(|project| project.id == completed.id && project.path == completed.path)
}

#[cfg(test)]
#[path = "../tests/unit/projects_test.rs"]
mod tests;
