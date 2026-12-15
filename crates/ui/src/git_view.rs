use super::*;
use deppilot_services::project_git::ProjectGit;

enum GitOperation {
    Refresh,
    Diff(String, bool),
    Stage(String, bool),
    StageAll,
    UnstageAll,
    Discard(String),
    Commit(String),
    Push,
}

fn refreshed_selection(
    previous: Option<String>,
    previous_staged: bool,
    unstaged: &[ChangedFile],
    staged: &[ChangedFile],
) -> (Option<String>, bool) {
    let files = if previous_staged { staged } else { unstaged };
    if previous
        .as_ref()
        .is_some_and(|path| files.iter().any(|file| &file.path == path))
    {
        return (previous, previous_staged);
    }
    if let Some(file) = unstaged.first() {
        (Some(file.path.clone()), false)
    } else {
        (
            staged.first().map(|file| file.path.clone()),
            !staged.is_empty(),
        )
    }
}

impl DepPilotView {
    fn can_push(&self) -> bool {
        !self.work.operation.is_busy()
            && self
                .git_status
                .as_ref()
                .is_some_and(|status| status.has_commits)
    }
    fn git_stage_all_button(
        &self,
        staged: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let files = if staged {
            &self.git_staged_files
        } else {
            &self.git_unstaged_files
        };
        let enabled = !self.work.operation.is_busy() && !files.is_empty();
        div()
            .id(if staged {
                "git-unstage-all"
            } else {
                "git-stage-all"
            })
            .w(px(24.))
            .h(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .bg(rgb(if enabled { 0x334155 } else { 0x1e293b }))
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x475569)))
            })
            .when(!enabled, |button| button.cursor_default().opacity(0.5))
            .child(if staged { "−" } else { "+" })
            .on_click(cx.listener(move |this, _, _, cx| {
                let files = if staged {
                    &this.git_staged_files
                } else {
                    &this.git_unstaged_files
                };
                if !this.work.operation.is_busy() && !files.is_empty() {
                    this.start_git_operation(
                        if staged {
                            GitOperation::UnstageAll
                        } else {
                            GitOperation::StageAll
                        },
                        cx,
                    );
                }
            }))
    }
    fn request_git_discard(&mut self, path: String, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        if let Some(project) = self
            .selected_project
            .and_then(|index| self.config.projects.get(index))
        {
            self.pending_git_discard = Some((project.id.clone(), path));
            cx.notify();
        }
    }

    fn git_discard_confirmation(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut card = div();
        let Some((project_id, path)) = &self.pending_git_discard else {
            return card;
        };
        let Some(project) = self
            .selected_project
            .and_then(|index| self.config.projects.get(index))
            .filter(|project| &project.id == project_id)
        else {
            return card;
        };
        let untracked = self
            .git_unstaged_files
            .iter()
            .any(|file| &file.path == path && file.status == '?');
        card=card.p_3().rounded_md().bg(rgb(0x3b2027)).flex().flex_col().gap_2()
            .child(i18n::text("이 파일의 변경 사항을 되돌릴까요?"))
            .child(format!("{} · {}{path}",project.name,if project.ssh.is_some(){"SSH · "}else{""}))
            .child(i18n::text(if untracked {"새 파일이 삭제됩니다. 이 작업은 취소할 수 없습니다."}else{"스테이징하지 않은 변경 사항이 삭제됩니다. 스테이징된 내용은 유지됩니다. 이 작업은 취소할 수 없습니다."}))
            .child(div().flex().gap_2()
                .child(Self::button_enabled("되돌리기", !self.work.operation.is_busy()).bg(rgb(0xb91c1c)).on_click(cx.listener(|this,_,_,cx| {
                    if this.work.operation.is_busy(){return;}
                    if let Some((id,path))=this.pending_git_discard.take()
                        && this.selected_project.and_then(|index|this.config.projects.get(index)).is_some_and(|project|project.id==id) {
                        this.start_git_operation(GitOperation::Discard(path),cx);
                    }
                    cx.notify();
                })))
                .child(Self::button("취소").on_click(cx.listener(|this,_,_,cx|{this.pending_git_discard=None;cx.notify();}))));
        card
    }
    fn git_commit_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let can_commit = !self.work.operation.is_busy() && !self.git_staged_files.is_empty();
        div()
            .p_4()
            .rounded_lg()
            .bg(rgb(0x172033))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().child(i18n::text("커밋 준비")))
                    .child(div().text_sm().text_color(rgb(0x94a3b8)).child(format!(
                        "{} {}",
                        self.git_staged_files.len(),
                        i18n::text("개 파일이 커밋에 포함됩니다")
                    ))),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .id("commit-message-input")
                            .flex_1()
                            .min_w_0()
                            .child(self.commit_input.clone()),
                    )
                    .child(
                        Self::button_enabled("Commit", can_commit)
                            .bg(rgb(if can_commit { 0x2563eb } else { 0x334155 }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.work.operation.is_busy()
                                    && !this.git_staged_files.is_empty()
                                {
                                    this.execute_commit(cx);
                                }
                            })),
                    ),
            )
            .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(
                "파일의 +로 커밋에 포함하고, −로 제외하세요. 메시지를 입력한 뒤 커밋합니다.",
            )))
    }
    fn git_project_selector(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_wrap().gap_2();
        let mut roots = HashSet::new();
        let active_root = self
            .selected_project
            .and_then(|index| self.config.projects.get(index))
            .map(project_root_key);
        for (index, project) in self
            .config
            .projects
            .iter()
            .enumerate()
            .filter(|(_, project)| self.scanned_project_ids.contains(&project.id))
        {
            let name = project_root_name(project);
            if !roots.insert(project_root_key(project)) {
                continue;
            }
            let selected = active_root == Some(project_root_key(project));
            list = list.child(
                div()
                    .id(("git-project-select", index))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(if selected { 0x1e3a5f } else { 0x111827 }))
                    .border_1()
                    .border_color(rgb(if selected { 0x60a5fa } else { 0x334155 }))
                    .when(!self.work.operation.is_busy(), |control| {
                        control.cursor_pointer()
                    })
                    .when(self.work.operation.is_busy(), |control| {
                        control.cursor_default()
                    })
                    .when(!self.work.operation.is_busy(), |control| {
                        control.hover(|style| style.bg(rgb(0x334155)))
                    })
                    .child(format!(
                        "{} {}{name}",
                        if selected { "●" } else { "○" },
                        if project.ssh.is_some() { "SSH · " } else { "" }
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.work.operation.is_busy() {
                            return;
                        }
                        this.selected_project = Some(index);
                        this.save_project_selection();
                        this.git_status = None;
                        this.git_diff.clear();
                        this.git_unstaged_files.clear();
                        this.git_staged_files.clear();
                        this.selected_git_file = None;
                        this.load_git_changes(cx);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x94a3b8))
                    .child(i18n::text("스캔된 프로젝트 · 작업 대상을 선택하세요")),
            )
            .when(self.scanned_project_ids.is_empty(), |content| {
                content.child(i18n::text("프로젝트 탭에서 먼저 스캔하세요"))
            })
            .child(list)
    }
    fn git_project_banner(&self) -> gpui::Div {
        let project = self
            .selected_project
            .and_then(|index| self.config.projects.get(index));
        let name = project
            .map(|project| project_root_name(project).to_owned())
            .unwrap_or_else(|| i18n::text("선택된 프로젝트가 없습니다"));
        div().p_3().rounded_md().bg(rgb(0x1e293b)).border_l_4().border_color(rgb(0x60a5fa))
            .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("현재 작업 프로젝트")))
            .child(div().mt_1().text_lg().child(name))
            .child(div().mt_1().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("Git 작업은 선택 프로젝트가 속한 저장소 전체에 적용됩니다. 위 목록에서 작업 대상을 변경할 수 있습니다.")))
    }
    pub(super) fn load_git_changes(&mut self, cx: &mut Context<Self>) {
        self.start_git_operation(GitOperation::Refresh, cx);
    }

    fn select_git_file(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        self.start_git_operation(GitOperation::Diff(path, staged), cx);
    }

    fn toggle_file_stage(&mut self, path: &str, staged: bool, cx: &mut Context<Self>) {
        self.start_git_operation(GitOperation::Stage(path.to_owned(), staged), cx);
    }

    fn execute_commit(&mut self, cx: &mut Context<Self>) {
        let message = self.commit_input.read(cx).text().trim().to_owned();
        if message.is_empty() {
            self.status = "커밋 메시지를 입력하세요".into();
            cx.notify();
            return;
        }
        self.start_git_operation(GitOperation::Commit(message), cx);
    }

    fn start_git_operation(&mut self, operation: GitOperation, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        if matches!(operation, GitOperation::Push) && !self.can_push() {
            return;
        }
        let Some(project) = self
            .selected_project
            .and_then(|index| self.config.projects.get(index))
            .cloned()
        else {
            self.status = "프로젝트를 먼저 선택하세요".into();
            return;
        };
        if !self.start_operation(OperationKind::Git) {
            return;
        }
        self.pending_git_discard = None;
        self.status = match &operation {
            GitOperation::Refresh => format!("Git 새로고침 중: {}", project.name),
            GitOperation::Diff(path, _) => format!("Git diff 조회 중: {path}"),
            GitOperation::Stage(path, true) => format!("Git unstage 중: {path}"),
            GitOperation::Stage(path, false) => format!("Git stage 중: {path}"),
            GitOperation::StageAll => format!("Git 전체 stage 중: {}", project.name),
            GitOperation::UnstageAll => format!("Git 전체 unstage 중: {}", project.name),
            GitOperation::Discard(path) => format!("Git 되돌리기 중: {path}"),
            GitOperation::Commit(_) => format!("Git 커밋 중: {}", project.name),
            GitOperation::Push => format!("Pushing: {}", project.name),
        };
        let previous = self.selected_git_file.clone();
        let previous_staged = self.git_diff_staged;
        let original_message = self.commit_input.read(cx).text().to_owned();
        let task = cx.background_executor().spawn(async move {
            let git = ProjectGit::new(&project);
            let mut selection = previous;
            let mut staged_selection = previous_staged;
            let mut committed = false;
            let outcome = (|| -> Result<_, String> {
                let message = match operation {
                    GitOperation::Refresh => None,
                    GitOperation::StageAll => {
                        git.stage_all()?;
                        staged_selection = true;
                        Some("전체 Stage 완료".into())
                    }
                    GitOperation::UnstageAll => {
                        git.unstage_all()?;
                        staged_selection = false;
                        Some("전체 Unstage 완료".into())
                    }
                    GitOperation::Discard(path) => {
                        git.discard_file(&path)?;
                        Some(format!("변경 사항 되돌리기 완료: {path}"))
                    }
                    GitOperation::Push => Some(git.push()?),
                    GitOperation::Diff(path, staged) => {
                        selection = Some(path);
                        staged_selection = staged;
                        None
                    }
                    GitOperation::Stage(path, staged) => {
                        if staged {
                            git.unstage_file(&path)
                        } else {
                            git.stage_file(&path)
                        }?;
                        selection = Some(path);
                        staged_selection = !staged;
                        Some(if staged {
                            "Unstage 완료".to_owned()
                        } else {
                            "Stage 완료".to_owned()
                        })
                    }
                    GitOperation::Commit(message) => {
                        let summary = git.commit(&message)?;
                        committed = true;
                        Some(format!("Commit 완료: {summary}"))
                    }
                };
                let (unstaged, staged) = git.working_changes()?;
                let status = git.status()?;
                (selection, staged_selection) =
                    refreshed_selection(selection, staged_selection, &unstaged, &staged);
                let diff = match &selection {
                    Some(path) => git
                        .diff_file(path, staged_selection)
                        .unwrap_or_else(|error| {
                            i18n::diagnostic(i18n::text(format!("diff 조회 실패: {error}")))
                        }),
                    None => String::new(),
                };
                Ok((
                    unstaged,
                    staged,
                    status,
                    selection,
                    staged_selection,
                    diff,
                    message,
                ))
            })();
            (project, committed, outcome)
        });
        cx.spawn(async move |view, cx| {
            let (project, committed, outcome) = task.await;
            let _ = view.update(cx, |this, cx| {
                this.work.operation.finish();
                let current = this
                    .selected_project
                    .and_then(|index| this.config.projects.get(index));
                if !current
                    .is_some_and(|current| current.id == project.id && current.path == project.path)
                {
                    cx.notify();
                    return;
                }
                if committed && this.commit_input.read(cx).text() == original_message {
                    this.commit_input.update(cx, |input, cx| input.clear(cx));
                }
                match outcome {
                    Ok((unstaged, staged, status, selection, staged_selection, diff, message)) => {
                        this.status = message.unwrap_or_else(|| {
                            format!("Changes {}개 · Staged {}개", unstaged.len(), staged.len())
                        });
                        this.git_unstaged_files = unstaged;
                        this.git_staged_files = staged;
                        this.git_status = Some(status);
                        this.selected_git_file = selection;
                        this.git_diff_staged = staged_selection;
                        this.git_diff = diff;
                    }
                    Err(error) => {
                        this.git_diff.clear();
                        this.status = if committed {
                            format!("Commit 완료 · Git 새로고침 실패: {error}")
                        } else {
                            format!("Git 작업 실패: {error}")
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn git_file_list(
        &self,
        files: &[ChangedFile],
        staged: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1();
        for (index, file) in files.iter().enumerate() {
            let path = file.path.clone();
            let action_path = path.clone();
            let discard_path = path.clone();
            let selected = self.git_diff_staged == staged
                && self.selected_git_file.as_deref() == Some(file.path.as_str());
            let status_color = match file.status {
                'A' | '?' => rgb(0x22c55e),
                'D' => rgb(0xef4444),
                'R' => rgb(0xa78bfa),
                _ => rgb(0xf59e0b),
            };
            list = list.child(
                div()
                    .id((
                        if staged {
                            "git-staged-file"
                        } else {
                            "git-file"
                        },
                        index,
                    ))
                    .flex()
                    .flex_shrink_0()
                    .justify_between()
                    .items_center()
                    .min_w_0()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .when(!self.work.operation.is_busy(), |control| {
                        control.cursor_pointer()
                    })
                    .when(self.work.operation.is_busy(), |control| {
                        control.cursor_default()
                    })
                    .when(selected, |style| style.bg(rgb(0x1e3a5f)))
                    .when(!self.work.operation.is_busy(), |control| {
                        control.hover(|style| style.bg(rgb(0x1e293b)))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(file.path.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(status_color).child(
                                if file.status == '?' { 'U' } else { file.status }.to_string(),
                            ))
                            .when(!staged, |actions| {
                                actions.child(
                                    div()
                                        .id(("git-discard-action", index))
                                        .w(px(24.))
                                        .h(px(24.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_md()
                                        .bg(rgb(0x334155))
                                        .text_color(rgb(0xfca5a5))
                                        .when(!self.work.operation.is_busy(), |control| {
                                            control.hover(|style| style.bg(rgb(0x7f1d1d)))
                                        })
                                        .child("↶")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.request_git_discard(discard_path.clone(), cx);
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .id((
                                        if staged {
                                            "git-unstage-action"
                                        } else {
                                            "git-stage-action"
                                        },
                                        index,
                                    ))
                                    .w(px(24.))
                                    .h(px(24.))
                                    .flex_shrink_0()
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(0x334155))
                                    .when(!self.work.operation.is_busy(), |control| {
                                        control.hover(|style| style.bg(rgb(0x475569)))
                                    })
                                    .text_color(rgb(0xffffff))
                                    .child(if staged { "−" } else { "+" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_file_stage(&action_path, staged, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_git_file(path.clone(), staged, cx);
                        cx.notify();
                    })),
            );
        }
        list
    }

    pub(super) fn git(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (branch, entries) = match &self.git_status {
            Some(status) => (
                status.branch.clone(),
                if status.is_clean() {
                    "Working tree clean".into()
                } else {
                    format!(
                        "{} {}",
                        self.git_unstaged_files.len(),
                        i18n::text("개 변경 파일")
                    )
                },
            ),
            None => ("선택 없음".into(), "프로젝트를 선택하고 Scan하세요.".into()),
        };
        let unstaged_files = self.git_file_list(&self.git_unstaged_files, false, cx);
        let staged_files = self.git_file_list(&self.git_staged_files, true, cx);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_2xl().child("Git"))
                            .child(
                                div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(
                                    "변경사항을 확인하고 커밋할 파일을 선택하세요",
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Self::button_enabled("Push", self.can_push())
                                    .bg(rgb(if self.can_push() { 0x2563eb } else { 0x334155 }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.start_git_operation(GitOperation::Push, cx)
                                    })),
                            )
                            .child(
                                Self::button_enabled("새로고침", !self.work.operation.is_busy())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_git_changes(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(self.git_project_selector(cx))
            .child(self.git_project_banner())
            .child(self.git_commit_card(cx))
            .when(self.pending_git_discard.is_some(), |content| {
                content.child(self.git_discard_confirmation(cx))
            })
            .child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x1e293b))
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(i18n::text(format!("Branch: {branch}")))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(i18n::text(entries)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(320.))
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
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(i18n::text(format!(
                                        "CHANGES · {}개",
                                        self.git_unstaged_files.len()
                                    )))
                                    .child(self.git_stage_all_button(false, cx)),
                            )
                            .child(
                                div()
                                    .id("git-unstaged-scroll")
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .child(unstaged_files),
                            )
                            .when(self.git_unstaged_files.is_empty(), |list| {
                                list.child(
                                    div()
                                        .p_3()
                                        .text_sm()
                                        .text_color(rgb(0x64748b))
                                        .child(i18n::text("변경 파일이 없습니다")),
                                )
                            })
                            .child(
                                div()
                                    .mt_3()
                                    .px_2()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(rgb(0x334155))
                                    .text_sm()
                                    .text_color(rgb(0x94a3b8))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(i18n::text(format!(
                                        "STAGED CHANGES · {}개",
                                        self.git_staged_files.len()
                                    )))
                                    .child(self.git_stage_all_button(true, cx)),
                            )
                            .child(
                                div()
                                    .id("git-staged-scroll")
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .child(staged_files),
                            )
                            .when(self.git_staged_files.is_empty(), |list| {
                                list.child(
                                    div()
                                        .p_3()
                                        .text_sm()
                                        .text_color(rgb(0x64748b))
                                        .child(i18n::text("+를 눌러 커밋할 파일을 추가하세요")),
                                )
                            })
                            .child(div().p_2().text_sm().text_color(rgb(0x64748b)).child(
                                i18n::text("U 새 파일 · M 수정 · A 추가 · D 삭제 · R 이름 변경"),
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .p_3()
                                    .rounded_md()
                                    .bg(rgb(0x1e293b))
                                    .mb_2()
                                    .flex()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .text_sm()
                                            .text_color(rgb(0x94a3b8))
                                            .child(self.selected_git_file.clone().unwrap_or_else(
                                                || i18n::text("파일을 선택하세요"),
                                            )),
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
                .child(i18n::text("표시할 diff가 없습니다.")),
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
                .child(i18n::text(format!(
                    "diff가 너무 커서 {MAX_LINES}줄까지만 표시합니다."
                ))),
        );
    }
    viewer
}

#[cfg(test)]
#[path = "../tests/unit/git_view_test.rs"]
mod tests;
