use super::*;

impl DepPilotView {
    pub(super) fn add_folder(
        &mut self,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("등록할 프로젝트 폴더 선택 (여러 개 선택 가능)".into()),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = view.update(cx, |this, cx| {
                    let mut added: usize = 0;
                    for path in paths {
                        added = added.saturating_add(this.register_path(&path));
                    }
                    this.save();
                    this.status = format!("프로젝트 {added}개를 등록했습니다");
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub(super) fn register_path(&mut self, root: &Path) -> usize {
        let detected = ProjectScanner::new(ScanOptions::default()).scan(root);
        let detected_from = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let paths: Vec<_> = if detected.is_empty() {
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
            self.config.projects.push(RegisteredProject {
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
        self.validation_results.clear();
        self.collapsed_validation_projects.clear();
        self.upgrade_confirmation = false;
        self.save();
        self.status = format!("프로젝트 {removed_count}개 등록을 삭제했습니다 (폴더는 유지됨)");
    }
    pub(super) fn toggle_all_projects(&mut self) {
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
    pub(super) fn scan_selected(&mut self) {
        if self.selected_projects.is_empty() {
            self.status = "먼저 프로젝트를 선택하세요".into();
            return;
        }
        let mut indices = self.selected_projects.iter().copied().collect::<Vec<_>>();
        indices.sort_unstable();
        let mut rows = Vec::new();
        let mut errors = Vec::new();
        for index in indices {
            let (mut project_rows, mut project_errors) = self.scan_project_dependencies(index);
            rows.append(&mut project_rows);
            errors.append(&mut project_errors);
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
    pub(super) fn rescan_updated_project(&mut self, project_index: usize) {
        let previous_latest = self
            .dependencies
            .iter()
            .filter(|row| row.project_index == project_index)
            .map(|row| {
                (
                    row.crate_name.clone(),
                    row.dependency.name.clone(),
                    row.latest.clone(),
                )
            })
            .collect::<Vec<_>>();
        let (mut rows, errors) = self.scan_project_dependencies(project_index);
        for row in &mut rows {
            row.latest = previous_latest
                .iter()
                .find(|(crate_name, dependency_name, _)| {
                    crate_name == &row.crate_name && dependency_name == &row.dependency.name
                })
                .and_then(|(_, _, latest)| latest.clone());
        }
        self.dependencies
            .retain(|row| row.project_index != project_index);
        self.dependencies.extend(rows);
        self.selected_dependencies.retain(|selection| {
            selection
                .split_once(':')
                .and_then(|(index, _)| index.parse::<usize>().ok())
                != Some(project_index)
        });
        let project_name = self
            .config
            .projects
            .get(project_index)
            .map(|project| project.name.as_str());
        if let Some(project_name) = project_name {
            self.vulnerabilities
                .retain(|finding| finding.project_name != project_name);
            self.request_failures
                .retain(|failure| failure.project_name != project_name);
        }
        self.collapsed_dependency_projects.insert(project_index);
        self.upgrade_confirmation = false;
        if self.selected_project == Some(project_index) {
            self.load_git_changes();
        }
        self.status = if errors.is_empty() {
            "업데이트한 프로젝트의 의존성만 다시 읽었습니다".into()
        } else {
            format!("업데이트한 프로젝트 재분석 오류 {}건", errors.len())
        };
    }
    fn scan_project_dependencies(&self, index: usize) -> (Vec<DependencyRow>, Vec<String>) {
        let Some(project) = self.config.projects.get(index) else {
            return (Vec::new(), Vec::new());
        };
        let mut parsed = Vec::new();
        let mut errors = Vec::new();
        if project.path.join("package.json").exists() {
            match npm::parse_manifest(&project.path.join("package.json")) {
                Ok(mut dependencies) => {
                    let package_lock = project.path.join("package-lock.json");
                    if package_lock.exists() {
                        if let Err(error) =
                            npm::apply_lock_versions(&package_lock, &mut dependencies)
                        {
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
    pub(super) fn validate_selected_projects(&mut self, cx: &mut Context<Self>) {
        if self.busy {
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
        self.busy = true;
        self.status = format!("선택한 프로젝트 {}개의 검증을 실행 중...", projects.len());
        let cancel = Arc::new(AtomicBool::new(false));
        self.validation_cancel = Some(Arc::clone(&cancel));
        self.validation_progress = None;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let mut results = Vec::new();
            for project in projects {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let commands = match validation::detect_commands(&project.path) {
                    Ok(commands) => commands,
                    Err(error) => {
                        results.push(ProjectValidationResult {
                            project_name: project.name,
                            project_path: project.path,
                            commands: Vec::new(),
                            error: Some(error.to_string()),
                        });
                        continue;
                    }
                };
                if commands.is_empty() {
                    results.push(ProjectValidationResult {
                        project_name: project.name,
                        project_path: project.path,
                        commands: Vec::new(),
                        error: Some("실행 가능한 build/test/lint 명령을 찾지 못했습니다".into()),
                    });
                    continue;
                }
                let mut command_results = Vec::new();
                let mut project_error = None;
                for command in commands {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let progress = ValidationProgress {
                        project_name: project.name.clone(),
                        command_label: command.label.clone(),
                    };
                    let _ = view.update(cx, |this, cx| {
                        this.status = format!(
                            "검증 실행 중: {} · {}",
                            progress.project_name, progress.command_label
                        );
                        this.validation_progress = Some(progress);
                        cx.notify();
                    });
                    let project_path = project.path.clone();
                    let command_cancel = Arc::clone(&cancel);
                    let task = executor.spawn(async move {
                        validation::run_command(&project_path, &command, &command_cancel)
                    });
                    match task.await {
                        Ok(result) => {
                            let was_cancelled = result.cancelled;
                            command_results.push(result);
                            if was_cancelled {
                                break;
                            }
                        }
                        Err(error) => {
                            project_error = Some(error.to_string());
                            break;
                        }
                    }
                }
                results.push(ProjectValidationResult {
                    project_name: project.name,
                    project_path: project.path,
                    commands: command_results,
                    error: project_error,
                });
            }
            let was_cancelled = cancel.load(Ordering::Relaxed);
            let _ = view.update(cx, |this, cx| {
                let succeeded = results.iter().filter(|result| result.succeeded()).count();
                let total = results.len();
                this.collapsed_validation_projects = results
                    .iter()
                    .map(|result| result.project_path.clone())
                    .collect();
                this.validation_results = results;
                this.busy = false;
                this.validation_progress = None;
                this.validation_cancel = None;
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
    pub(super) fn cancel_validation(&mut self) {
        let Some(cancel) = &self.validation_cancel else {
            return;
        };
        cancel.store(true, Ordering::Relaxed);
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
    fn project_list(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_2();
        let mut previous_root: Option<&str> = None;
        for (index, project) in self.config.projects.iter().enumerate() {
            let root_name = project_root_name(project);
            if previous_root != Some(root_name) {
                previous_root = Some(root_name);
                let project_count = self
                    .config
                    .projects
                    .iter()
                    .filter(|candidate| project_root_name(candidate) == root_name)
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
                        .child(format!("{root_name}"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x94a3b8))
                                .child(format!("프로젝트 {project_count}개")),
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
                    .cursor_pointer()
                    .child(format!(
                        "{} {}",
                        if selected { "☑" } else { "☐" },
                        project.name
                    ))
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
                    .child(format!(
                        "{} {}",
                        if command.cancelled {
                            "■"
                        } else if command.success {
                            "✓"
                        } else {
                            "✕"
                        },
                        command.label
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(command.command.clone()),
                    )
                    .when(!command.output.is_empty(), |content| {
                        content.child(div().mt_2().text_sm().child(command.output.clone()))
                    }),
            );
        }
        if let Some(error) = &project.error {
            command_results = command_results.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c1d1d))
                    .child(error.clone()),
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
                .child(format!(
                    "{} {} · {}",
                    if collapsed { "▶" } else { "▼" },
                    project.project_name,
                    if project.succeeded() {
                        "성공"
                    } else {
                        "실패"
                    }
                ))
                .child(format!("명령 {}개", project.commands.len()))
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
        let all_selected = !self.config.projects.is_empty()
            && self.selected_projects.len() == self.config.projects.len()
            && (0..self.config.projects.len()).all(|index| self.selected_projects.contains(&index));
        let list = self.project_list(cx);
        let mut validation_results = div().flex().flex_col().gap_3();
        for (project_index, project) in self.validation_results.iter().enumerate() {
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
                div()
                    .flex()
                    .gap_2()
                    .child(Self::button("선택 프로젝트 Scan").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.scan_selected();
                            cx.notify();
                        },
                    )))
                    .child(
                        Self::button(if self.validation_cancel.is_some() {
                            "검증 실행 중..."
                        } else if self.busy {
                            "작업 진행중..."
                        } else {
                            "선택 프로젝트 검증"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.validate_selected_projects(cx);
                            cx.notify();
                        })),
                    ),
            )
            .when(
                self.validation_progress.is_some() || !self.validation_results.is_empty(),
                |content| content.child(div().text_2xl().child("검증 결과")),
            )
            .when_some(self.validation_progress.clone(), |content, progress| {
                content.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0x1e3a5f))
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(format!(
                            "검증 실행 중: {} · {}",
                            progress.project_name, progress.command_label
                        ))
                        .child(
                            div()
                                .id("cancel-validation")
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xb91c1c))
                                .hover(|style| style.bg(rgb(0x991b1b)))
                                .cursor_pointer()
                                .child("검증 중단")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_validation();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!self.validation_results.is_empty(), |content| {
                content.child(validation_results)
            })
    }
}
