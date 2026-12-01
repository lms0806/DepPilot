use super::*;

impl DepPilotView {
    pub(super) fn button(label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
        let label = label.into();
        div()
            .id(label.clone())
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x2563eb))
            .hover(|s| s.bg(rgb(0x1d4ed8)))
            .cursor_pointer()
            .child(label)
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
            .when(self.page == page, |s| s.bg(rgb(0x1e293b)))
            .hover(|s| s.bg(rgb(0x1e293b)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                cx.notify();
            }))
    }
    pub(super) fn dashboard(&self) -> gpui::Div {
        let update_summary =
            summarize_updates(self.dependencies.iter().map(dependency_update_kind));
        let updates = update_summary.total;
        let critical_vulnerabilities = self
            .vulnerabilities
            .iter()
            .filter(|finding| finding.vulnerability.severity == Severity::Critical)
            .count();
        let guidance = if self.busy {
            self.status.clone()
        } else if self.security_checked {
            format!(
                "최신 버전 및 보안 검사 완료 · 업데이트 가능 {updates}개 · 취약점 {}개 · 요청 실패 {}건",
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
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child("Dashboard"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .child(card("등록 프로젝트", self.config.projects.len()))
                    .child(card("의존성", self.dependencies.len()))
                    .child(update_summary_card(
                        updates,
                        update_summary.major,
                        update_summary.minor,
                        update_summary.patch,
                        update_summary.pre_release,
                    ))
                    .child(card("취약점", self.vulnerabilities.len()))
                    .child(card("Critical 취약점", critical_vulnerabilities)),
            )
            .child(div().text_color(rgb(0x94a3b8)).child(guidance))
            .child(
                div()
                    .text_color(rgb(0x94a3b8))
                    .child(format!("마지막 검사 시각: {last_scan}")),
            )
    }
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
                .child(label.to_owned()),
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
                .child("업데이트 가능"),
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
