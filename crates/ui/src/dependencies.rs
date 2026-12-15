use super::*;
use std::mem::take;

impl DepPilotView {
    pub(super) fn check_network(&mut self, cx: &mut Context<Self>) {
        let audit_projects = self
            .selected_projects
            .iter()
            .filter_map(|index| self.config.projects.get(*index).cloned())
            .collect();
        self.check_network_for(audit_projects, cx);
    }

    pub(super) fn check_network_for(
        &mut self,
        audit_projects: Vec<RegisteredProject>,
        cx: &mut Context<Self>,
    ) {
        if self.operation.is_busy() {
            return;
        }
        if self.dependencies.is_empty() {
            self.status = "먼저 의존성을 스캔하세요".into();
            return;
        }
        if !self.start_operation(OperationKind::SecurityScan) {
            return;
        }
        // Invalidate the old deadline and count a full interval from this check's start.
        self.restart_auto_check(cx);
        self.security_checked = false;
        self.status = "최신 버전과 취약점을 확인 중...".into();
        self.request_failures.clear();
        self.scan_checks.clear();
        let rows = self.dependencies.clone();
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
                this.dependency_list_dirty = true;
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
            result.checks.extend(latest.checks);
            let _ = view.update(cx, |this, cx| {
                this.dependency_list_dirty = true;
                this.dependencies = result.dependencies;
                this.vulnerabilities = result.findings;
                this.request_failures = result.failures;
                this.scan_checks = result.checks;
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
    pub(super) fn toggle_hide_up_to_date(&mut self) {
        self.dependency_list_dirty = true;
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
        if !self.operation.awaiting_confirmation() {
            return;
        }
        if self.target_version_input.read(cx).text().trim() != self.prepared_exact_version {
            self.operation.dismiss_confirmation();
            self.status = i18n::text("목표 버전이 변경되었습니다. 다시 업데이트 계획을 확인하세요");
            return;
        }
        let mut plans = Vec::new();
        for plan in take(&mut self.prepared_upgrade_plans) {
            match UpdatePlanner::prepare(plan.index, plan.project, plan.updates) {
                Ok(plan) => plans.push(plan),
                Err(error) => {
                    self.operation.dismiss_confirmation();
                    self.status = error;
                    return;
                }
            }
        }
        if plans.is_empty() {
            self.operation.dismiss_confirmation();
            return;
        }
        if !self.start_operation(OperationKind::Update) {
            return;
        }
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
}

impl DepPilotView {
    pub(super) fn dependency_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .w_full()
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
                        Self::button_enabled(if self.operation.is_busy() { "처리 중..." } else { "최신 버전 + OSV 검사" }, !self.operation.is_busy() && !self.dependencies.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| { if !this.operation.is_busy() { this.check_network(cx); cx.notify(); } })),
                    ).child(
                        Self::button_enabled("선택 항목 업데이트", !self.operation.is_busy() && !self.selected_dependencies.is_empty())
                            .bg(rgb(0x2563eb))
                            .on_click(cx.listener(|this, _, _, cx| { if !this.operation.is_busy() { this.prepare_upgrade(cx); cx.notify(); } })),
                    )),
            )
            .child(self.update_target_controls(cx))
            .when(self.operation.awaiting_confirmation(), |content| content.child(
                div().p_3().rounded_md().bg(rgb(0x4c2f16)).flex().justify_between().items_center()
                    .child(i18n::text(format!("선택한 {}개 패키지를 프로젝트별로 업데이트하고 검증합니다. 실패·취소 시 manifest와 lock 파일을 복원합니다. 빌드 산출물과 스크립트 부수 효과는 복원하지 않습니다.", self.selected_dependencies.len())))
                    .child(Self::button_enabled("업데이트 실행 승인", !self.operation.is_busy()).on_click(cx.listener(|this, _, _, cx| { this.execute_upgrade(cx); cx.notify(); })))
            ))
            .when(self.operation.awaiting_confirmation(), |content| content.child(self.upgrade_preview()))
            .when(!self.upgrade_errors.is_empty(),|content|content.child(self.upgrade_error_banner(cx)))
            .when(self.dependencies.is_empty(), |content| content.child(div().p_6().rounded_lg().bg(rgb(0x1e293b))
                .child(i18n::text("아직 불러온 라이브러리가 없습니다"))
                .child(div().mt_2().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("프로젝트 탭에서 항목을 선택한 뒤 ‘선택 프로젝트 Scan’을 실행하세요.")))))
    }
}

impl DepPilotView {
    fn upgrade_error_banner(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .p_3()
            .rounded_md()
            .bg(rgb(0x4c2f16))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(i18n::text("업데이트 실패"))
                    .child(Self::button("닫기").id("dismiss-upgrade-errors").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.upgrade_errors.clear();
                            cx.notify();
                        }),
                    )),
            )
            .children(
                self.upgrade_errors
                    .iter()
                    .map(|error| div().child(i18n::diagnostic(i18n::text(error)))),
            )
    }
}

pub(super) fn dependency_version_columns(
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
pub(super) fn dependency_selection_key(row: &DependencyRow) -> DependencyIdentity {
    row.identity()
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
