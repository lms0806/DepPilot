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
    pub(super) fn register_path(&mut self, root: PathBuf) -> usize {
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
}

impl DepPilotView {
    pub(super) fn projects(&self, cx: &mut Context<Self>) -> gpui::Div {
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
}
