use super::*;

impl DepPilotView {
    pub(super) fn check_network(&mut self, cx: &mut Context<Self>) {
        if self.operation.is_busy() {
            return;
        }
        if self.dependencies.is_empty() {
            self.status = "먼저 의존성을 스캔하세요".into();
            return;
        }
        if !self.operation.start(OperationKind::SecurityScan) {
            return;
        }
        self.security_checked = false;
        self.status = "최신 버전과 취약점을 확인 중...".into();
        self.request_failures.clear();
        let rows = self.dependencies.clone();
        let audit_projects = self
            .selected_projects
            .iter()
            .filter_map(|index| self.config.projects.get(*index).cloned())
            .collect::<Vec<_>>();
        let (progress_tx, progress_rx) = mpsc::channel();
        self.track_task_progress(progress_rx, cx);
        let task = cx.background_executor().spawn(async move {
            SecurityScanService::latest_versions(rows, |label| {
                let _ = progress_tx.send(label.replace("버전·OSV 검사", "최신 버전 조회"));
            })
        });
        cx.spawn(async move |view, cx| {
            let latest = task.await;
            let _ = view.update(cx, |this, cx| {
                this.dependencies = latest.dependencies.clone();
                this.request_failures = latest.failures.clone();
                this.status = i18n::text("최신 버전 조회 완료 · 보안 검사 진행 중...");
                cx.notify();
            });
            let (security_tx, security_rx) = mpsc::channel();
            let _ = view.update(cx, |this, cx| this.track_task_progress(security_rx, cx));
            let task = cx.background_executor().spawn(async move {
                SecurityScanService::security_only(latest.dependencies, audit_projects, |label| {
                    let _ = security_tx.send(label.replace("버전·OSV 검사", "OSV 검사"));
                })
            });
            let mut result = task.await;
            result.failures.extend(latest.failures);
            let _ = view.update(cx, |this, cx| {
                this.dependencies = result.dependencies;
                this.vulnerabilities = result.findings;
                this.request_failures = result.failures;
                this.security_checked = true;
                this.operation.finish();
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
        if self.operation.is_busy() {
            return;
        }
        if self.selected_dependencies.is_empty() {
            self.status = "업데이트할 라이브러리를 먼저 선택하세요".into();
            return;
        }
        self.operation.request_confirmation();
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
                .map(dependency_selection_key)
                .collect::<Vec<_>>();
            for key in hidden {
                self.selected_dependencies.remove(&key);
            }
            self.operation.dismiss_confirmation();
        }
    }
    pub(super) fn execute_upgrade(&mut self, cx: &mut Context<Self>) {
        if self.operation.is_busy() {
            return;
        }
        let mut indices = self
            .dependencies
            .iter()
            .filter(|row| {
                self.selected_dependencies
                    .contains(&dependency_selection_key(row))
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
        if !self.operation.start(OperationKind::Update) {
            return;
        }
        self.upgrade_errors.clear();
        self.operation.dismiss_confirmation();
        self.status = format!("프로젝트 {}개 업데이트 시작...", plans.len());
        let Some(cancel) = self.operation.cancel_token() else {
            return;
        };
        self.operation.set_progress(
            self.operation.id(),
            ValidationProgress {
                project_name: "업데이트 트랜잭션".into(),
                command_label: "업데이트 및 검증".into(),
            },
        );
        cx.spawn(async move |view, cx| {
            let mut succeeded = Vec::new();
            let mut errors = Vec::new();
            let mut validation_results = Vec::new();
            let total = plans.len();
            for (position, plan) in plans.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let project = plan.project.clone();
                let name = project.name.clone();
                let _ = view.update(cx, |this, cx| {
                    this.status = format!(
                        "업데이트 진행 중: {}/{} · {name}",
                        position.saturating_add(1),
                        total
                    );
                    cx.notify();
                });
                let command_cancel = Arc::clone(&cancel);
                let (progress_tx, progress_rx) = mpsc::channel();
                let _ = view.update(cx, |this, cx| {
                    this.track_validation_progress(name.clone(), progress_rx, cx);
                });
                let task = cx.background_executor().spawn(async move {
                    let validation_result =
                        UpdateExecutor::execute(&plan, &command_cancel, |label| {
                            let _ = progress_tx.send(label.to_owned());
                        });
                    let (rows, errors) = scan::project_dependencies(0, &plan.project);
                    (validation_result, rows, errors)
                });
                let (validation_result, rows, scan_errors) = task.await;
                let result = validation_result.error.clone();
                validation_results.push(validation_result);
                let _ = view.update(cx, |this, cx| {
                    this.apply_updated_project_scan(&project, rows, &scan_errors);
                    cx.notify();
                });
                match result {
                    None => succeeded.push(project),
                    Some(error) => errors.push(format!("{name}: {error}")),
                }
            }
            let _ = view.update(cx, |this, cx| {
                this.operation.finish();
                this.upgrade_errors = errors;
                this.validation_results = validation_results;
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
                        .contains(&dependency_selection_key(row))
            })
            .collect::<Vec<_>>();
        let Some(project) = self.config.projects.get(project_index).cloned() else {
            self.status = "선택한 프로젝트를 찾을 수 없습니다".into();
            self.operation.dismiss_confirmation();
            return None;
        };
        match UpdatePlanner::from_rows(project_index, project, selected_rows) {
            Ok(plan) => Some(plan),
            Err(error) => {
                self.status = error;
                self.operation.dismiss_confirmation();
                None
            }
        }
    }
}

impl DepPilotView {
    fn grouped_dependency_rows(&self) -> Vec<(usize, &DependencyRow)> {
        let mut rows = self.dependencies.iter().enumerate().collect::<Vec<_>>();
        // 재스캔으로 끝에 추가된 항목도 같은 루트·프로젝트끼리 모아서 표시한다.
        rows.sort_by_key(|(_, row)| {
            (
                self.config
                    .projects
                    .get(row.project_index)
                    .map_or(row.project_name.as_str(), project_root_name),
                row.project_index,
            )
        });
        rows
    }

    fn dependency_list(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1();
        let mut previous_root: Option<String> = None;
        let mut previous_project = None;
        let mut previous_crate: Option<(usize, String)> = None;
        for (row_index, row) in self.grouped_dependency_rows() {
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
                    .child(i18n::text(format!("전체 {dependency_count}")))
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
                        .child(i18n::text(format!(
                            "{} {}",
                            if collapsed { "▶" } else { "▼" },
                            row.project_name
                        )))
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
                            .child(i18n::text(format!("크레이트 · {crate_name}"))),
                    );
                }
            }
            let selection_key = dependency_selection_key(row);
            let selected = self.selected_dependencies.contains(&selection_key);
            let current = row
                .dependency
                .current_version
                .as_deref()
                .unwrap_or("lock 없음");
            let latest = row.latest.as_deref().unwrap_or("확인 전");
            let update_kind = dependency_update_kind(row);
            let (_, badge) = match update_kind {
                UpdateKind::Major => (rgb(0x3f1d2e), Some(("MAJOR", rgb(0xef4444)))),
                UpdateKind::Minor => (rgb(0x332e16), Some(("MINOR", rgb(0xf59e0b)))),
                UpdateKind::Patch => (rgb(0x12352b), Some(("PATCH", rgb(0x22c55e)))),
                UpdateKind::PreRelease => (rgb(0x302557), Some(("PRE", rgb(0xa78bfa)))),
                _ => (rgb(0x0f172a), None),
            };
            let background = rgb(if selected { 0x1e3a5f } else { 0x111827 });
            let version = dependency_version_columns(current, latest, badge);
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
                    .hover(|style| style.bg(rgb(0x1e293b)))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(if selected { "☑" } else { "☐" })
                            .child(i18n::text(format!(
                                "{} ({})",
                                row.dependency.name,
                                ecosystem(row.dependency.ecosystem)
                            ))),
                    )
                    .child(version)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.selected_dependencies.remove(&selection_key) {
                            this.selected_dependencies.insert(selection_key.clone());
                        }
                        this.operation.dismiss_confirmation();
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
                    .flex_wrap().gap_3()
                    .child(div().flex().flex_col().gap_1().child(div().text_2xl().child(i18n::text("라이브러리")))
                        .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(format!("의존성 {}개 · 프로젝트별 버전 확인 및 업데이트", self.dependencies.len())))))
                    .child(div().child(i18n::text(format!("{}개 선택", self.selected_dependencies.len()))))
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
                            .child(i18n::text(format!(
                                "{} 최신 버전 숨기기",
                                if self.hide_up_to_date_dependencies {
                                    "☑"
                                } else {
                                    "☐"
                                }
                            )))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_hide_up_to_date();
                                cx.notify();
                            })),
                    )
                    .child(div().flex().flex_wrap().gap_2().child(
                        Self::button(if self.operation.is_busy() { "처리 중..." } else { "최신 버전 + OSV 검사" })
                            .on_click(cx.listener(|this, _, _, cx| { if !this.operation.is_busy() { this.check_network(cx); cx.notify(); } })),
                    ).child(
                        Self::button("선택 항목 업데이트")
                            .bg(rgb(0x2563eb))
                            .on_click(cx.listener(|this, _, _, cx| { if !this.operation.is_busy() { this.prepare_upgrade(); cx.notify(); } })),
                    )),
            )
            .when(self.operation.awaiting_confirmation(), |content| content.child(
                div().p_3().rounded_md().bg(rgb(0x4c2f16)).flex().justify_between().items_center()
                    .child(i18n::text(format!("선택한 {}개 패키지를 프로젝트별로 업데이트하고 검증합니다. 실패·취소 시 manifest와 lock 파일을 복원합니다. 빌드 산출물과 스크립트 부수 효과는 복원하지 않습니다.", self.selected_dependencies.len())))
                    .child(Self::button("업데이트 실행 승인").on_click(cx.listener(|this, _, _, cx| { this.execute_upgrade(cx); cx.notify(); })))
            ))
            .children(self.upgrade_errors.iter().map(|error| div().p_3().rounded_md().bg(rgb(0x4c2f16)).child(i18n::text(format!("업데이트 실패 · {error}")))))
            .when(self.dependencies.is_empty(), |content| content.child(div().p_6().rounded_lg().bg(rgb(0x1e293b))
                .child(i18n::text("아직 불러온 라이브러리가 없습니다"))
                .child(div().mt_2().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("프로젝트 탭에서 항목을 선택한 뒤 ‘선택 프로젝트 Scan’을 실행하세요.")))))
            .child(list)
    }
}

fn dependency_version_columns(
    current: &str,
    latest: &str,
    badge: Option<(&'static str, gpui::Rgba)>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .w(px(340.))
        .flex_shrink_0()
        .when_some(badge, |content, (label, color)| {
            content.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(color)
                    .text_sm()
                    .child(label),
            )
        })
        .child(
            div()
                .w(px(100.))
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child(i18n::text(current)),
        )
        .child("→")
        .child(
            div()
                .w(px(100.))
                .text_sm()
                .text_color(rgb(0xe2e8f0))
                .child(i18n::text(latest)),
        )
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
pub(super) fn dependency_selection_key(row: &DependencyRow) -> String {
    format!(
        "{}:{:?}:{:?}:{:?}:{:?}:{}",
        row.project_id,
        row.manifest_path,
        row.crate_name,
        row.dependency.ecosystem,
        row.dependency.kind,
        row.dependency.name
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
        .child(i18n::text(format!("{label} {count}")))
}

#[cfg(test)]
#[path = "../tests/unit/dependencies_test.rs"]
mod tests;
