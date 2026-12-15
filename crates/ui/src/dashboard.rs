use super::*;

impl DepPilotView {
    pub(super) fn button(label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
        Self::button_enabled(label, true)
    }
    pub(super) fn button_enabled(
        label: impl Into<SharedString>,
        enabled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let label: SharedString = label.into();
        let label: SharedString = i18n::text(label.as_ref()).into();
        div()
            .id(label.clone())
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x334155))
            .bg(rgb(0x1e293b))
            .when(enabled, |button| {
                button.cursor_pointer().hover(|s| s.bg(rgb(0x334155)))
            })
            .when(!enabled, |button| button.cursor_default().opacity(0.5))
            .child(i18n::text(label))
    }
    pub(super) fn nav(
        &self,
        page: Page,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(label)
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .border_l_2()
            .border_color(rgb(if self.page == page {
                0x60a5fa
            } else {
                0x111827
            }))
            .when(self.page == page, |s| {
                s.bg(rgb(0x1e3a5f)).text_color(rgb(0xbfdbfe))
            })
            .hover(|s| s.bg(rgb(0x1e293b)))
            .child(i18n::text(label))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                if page == Page::Git {
                    this.load_git_changes(cx);
                }
                cx.notify();
            }))
    }
    pub(super) fn dashboard(&self) -> gpui::Div {
        let incomplete_checks = self
            .scan_checks
            .iter()
            .any(|check| !matches!(check.status, ScanStatus::Completed));
        let update_summary =
            summarize_updates(self.dependencies.iter().map(dependency_update_kind));
        let updates = update_summary.total;
        let severity_count = |severity| {
            self.vulnerabilities
                .iter()
                .filter(|finding| finding.vulnerability.severity == severity)
                .count()
        };
        let guidance = if self.work.operation.is_busy() {
            self.status.clone()
        } else if self.security_checked {
            format!(
                "{} · 업데이트 가능 {updates}개 · 취약점 {}개 · 요청 실패 {}건",
                if incomplete_checks {
                    "일부 검사 미완료"
                } else {
                    "최신 버전 및 보안 검사 완료"
                },
                self.vulnerabilities.len(),
                self.request_failures.len()
            )
        } else if !self.dependencies.is_empty() {
            format!(
                "의존성 Scan 완료 · {}개를 찾았습니다. Dependencies에서 최신 버전 + OSV 검사를 실행하세요.",
                self.dependencies.len()
            )
        } else if self.selected_projects.is_empty() {
            "Projects에서 하나 이상의 프로젝트를 선택하세요.".into()
        } else {
            "선택한 프로젝트의 Scan을 실행하세요.".into()
        };
        let last_scan = self
            .config
            .settings
            .last_scan_unix_seconds
            .map(format_unix_timestamp)
            .unwrap_or_else(|| "아직 검사하지 않음".into());
        let inspection_state = if self.work.operation.is_busy() {
            "검사 진행 중"
        } else if self.security_checked {
            if incomplete_checks {
                "일부 검사 미완료"
            } else {
                "검사 완료"
            }
        } else {
            "검사 전"
        };
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_2xl().child("Dashboard"))
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(if self.security_checked && incomplete_checks {
                                rgb(0x4c2f16)
                            } else if self.security_checked {
                                rgb(0x14532d)
                            } else {
                                rgb(0x334155)
                            })
                            .text_sm()
                            .child(i18n::text(inspection_state)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_title("프로젝트 현황"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_4()
                            .child(card("등록 프로젝트", self.config.projects.len()))
                            .child(card("확인한 의존성", self.dependencies.len()))
                            .child(update_summary_card(
                                updates,
                                update_summary.major,
                                update_summary.minor,
                                update_summary.patch,
                                update_summary.pre_release,
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_title("보안 현황"))
                    .child(security_summary_card(
                        self.vulnerabilities.len(),
                        severity_count(Severity::Critical),
                        severity_count(Severity::High),
                        severity_count(Severity::Medium),
                        severity_count(Severity::Low),
                        self.request_failures.len(),
                    )),
            )
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(0x172033))
                    .border_l_4()
                    .border_color(rgb(0x3b82f6))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x93c5fd))
                            .child(i18n::text("다음 작업")),
                    )
                    .child(div().mt_2().child(i18n::text(guidance)))
                    .child(
                        div()
                            .mt_2()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(i18n::text(format!("마지막 검사: {last_scan}"))),
                    ),
            )
    }
}

pub(super) fn section_title(label: &'static str) -> gpui::Div {
    div()
        .text_lg()
        .text_color(rgb(0xe2e8f0))
        .child(i18n::text(label))
}

pub(super) fn security_summary_card(
    total: usize,
    critical: usize,
    high: usize,
    medium: usize,
    low: usize,
    failures: usize,
) -> gpui::Div {
    div()
        .p_4()
        .rounded_lg()
        .bg(rgb(0x1e293b))
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x94a3b8))
                        .child(i18n::text("발견된 취약점")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(if failures > 0 {
                            rgb(0xfca5a5)
                        } else {
                            rgb(0x94a3b8)
                        })
                        .child(i18n::text(format!("요청 실패 {failures}건"))),
                ),
        )
        .child(div().text_2xl().mt_2().child(total.to_string()))
        .child(
            div()
                .mt_3()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(security_severity_badge(Severity::Critical, critical))
                .child(security_severity_badge(Severity::High, high))
                .child(security_severity_badge(Severity::Medium, medium))
                .child(security_severity_badge(Severity::Low, low)),
        )
}

pub(super) fn card(label: &str, value: usize) -> gpui::Div {
    div()
        .w(px(180.))
        .p_4()
        .rounded_lg()
        .bg(rgb(0x1e293b))
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child(i18n::text(label)),
        )
        .child(div().text_2xl().mt_2().child(value.to_string()))
}
pub(super) fn update_summary_card(
    total: usize,
    major: usize,
    minor: usize,
    patch: usize,
    pre_release: usize,
) -> gpui::Div {
    div()
        .w(px(280.))
        .p_4()
        .rounded_lg()
        .bg(rgb(0x1e293b))
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child(i18n::text("업데이트 가능")),
        )
        .child(div().text_2xl().mt_2().child(total.to_string()))
        .child(
            div()
                .mt_2()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(update_count_badge("MAJOR", major, rgb(0xef4444)))
                .child(update_count_badge("MINOR", minor, rgb(0xf59e0b)))
                .child(update_count_badge("PATCH", patch, rgb(0x22c55e)))
                .when(pre_release > 0, |summary| {
                    summary.child(update_count_badge("PRE", pre_release, rgb(0xa78bfa)))
                }),
        )
}
pub(super) fn interval_label(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}초")
    } else {
        format!("{}분", seconds / 60)
    }
}
#[allow(clippy::arithmetic_side_effects)]
pub(super) fn format_unix_timestamp(seconds: u64) -> String {
    let Ok(seconds) = i64::try_from(seconds) else {
        return "알 수 없음".into();
    };
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let hour = seconds_of_day / 3_600;
    let minute = seconds_of_day % 3_600 / 60;
    let second = seconds_of_day % 60;

    let shifted_days = days + 719_468;
    let era = if shifted_days >= 0 {
        shifted_days
    } else {
        shifted_days - 146_096
    } / 146_097;
    let day_of_era = shifted_days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = month_position + if month_position < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}
pub(super) fn ecosystem(value: Ecosystem) -> &'static str {
    match value {
        Ecosystem::Npm => "npm",
        Ecosystem::Cargo => "Cargo",
    }
}
