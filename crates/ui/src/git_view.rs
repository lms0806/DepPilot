use super::*;

impl DepPilotView {
    pub(super) fn load_git_changes(&mut self) {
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
    pub(super) fn select_git_file(&mut self, path: String, staged: bool) {
        let Some(index) = self.selected_project else {
            return;
        };
        let project_path = &self.config.projects[index].path;
        self.git_diff = deppilot_core::git::diff_file(project_path, &path, staged)
            .unwrap_or_else(|error| format!("diff 조회 실패: {error}"));
        self.selected_git_file = Some(path);
        self.git_diff_staged = staged;
    }
    pub(super) fn toggle_file_stage(&mut self, path: &str, staged: bool) {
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
    pub(super) fn execute_commit(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn git(&self, cx: &mut Context<Self>) -> gpui::Div {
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
}

pub(super) fn render_diff(diff: &str) -> gpui::Stateful<gpui::Div> {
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
