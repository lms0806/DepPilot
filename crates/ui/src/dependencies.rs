use super::*;

impl DepPilotView {
    pub(super) fn toggle_hide_up_to_date(&mut self) {
        self.dependency_list_dirty = true;
        self.hide_up_to_date_dependencies = !self.hide_up_to_date_dependencies;
        self.config.settings.hide_up_to_date_dependencies = self.hide_up_to_date_dependencies;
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
            self.work.operation.dismiss_confirmation();
        }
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
                                if let Err(error) = this.config.save(&this.config_path) {
                                    this.status = format!("설정 저장 실패: {error}");
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex().flex_wrap().gap_2().child(
                        Self::button_enabled(if self.work.operation.is_busy() { "처리 중..." } else { "최신 버전 + OSV 검사" }, !self.work.operation.is_busy() && !self.dependencies.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| { if !this.work.operation.is_busy() { this.check_network(cx); cx.notify(); } })),
                    ).child(
                        Self::button_enabled("선택 항목 업데이트", !self.work.operation.is_busy() && !self.selected_dependencies.is_empty())
                            .bg(rgb(0x2563eb))
                            .on_click(cx.listener(|this, _, _, cx| { if !this.work.operation.is_busy() { this.prepare_upgrade(cx); cx.notify(); } })),
                    )),
            )
            .child(self.update_target_controls(cx))
            .when(self.work.operation.awaiting_confirmation(), |content| content.child(
                div().p_3().rounded_md().bg(rgb(0x4c2f16)).flex().justify_between().items_center()
                    .child(i18n::text(format!("선택한 {}개 패키지를 프로젝트별로 업데이트하고 검증합니다. 실패·취소 시 manifest와 lock 파일을 복원합니다. 빌드 산출물과 스크립트 부수 효과는 복원하지 않습니다.", self.selected_dependencies.len())))
                    .child(Self::button_enabled("업데이트 실행 승인", !self.work.operation.is_busy()).on_click(cx.listener(|this, _, _, cx| { this.execute_upgrade(cx); cx.notify(); })))
            ))
            .when(self.work.operation.awaiting_confirmation(), |content| content.child(self.upgrade_preview()))
            .when(!self.work.upgrade_errors.is_empty(),|content|content.child(self.upgrade_error_banner(cx)))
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
                            this.work.upgrade_errors.clear();
                            cx.notify();
                        }),
                    )),
            )
            .children(
                self.work
                    .upgrade_errors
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
