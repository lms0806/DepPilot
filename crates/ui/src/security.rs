use super::*;

impl DepPilotView {
    fn selectable_description(
        &self,
        key: String,
        text: String,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use gpui::{ClipboardItem, HighlightStyle, MouseButton, StyledText};
        let selection = self
            .security_text_selection
            .as_ref()
            .filter(|(id, _, _)| id == &key)
            .map(|(_, anchor, end)| (*anchor).min(*end)..(*anchor).max(*end));
        let styled =
            StyledText::new(text.clone()).with_highlights(selection.into_iter().map(|range| {
                (
                    range,
                    HighlightStyle {
                        background_color: Some(rgb(0x1d4ed8).into()),
                        ..Default::default()
                    },
                )
            }));
        let down_layout = styled.layout().clone();
        let move_layout = styled.layout().clone();
        let down_key = key.clone();
        let move_key = key.clone();
        div()
            .id(SharedString::from(format!("description-{key}")))
            .track_focus(&self.security_text_focus)
            .cursor_text()
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let index = down_layout
                        .index_for_position(event.position)
                        .unwrap_or_else(|index| index);
                    this.security_text_selection = Some((down_key.clone(), index, index));
                    this.security_text_dragging = true;
                    window.focus(&this.security_text_focus);
                    cx.notify();
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    if this.security_text_dragging
                        && event.pressed_button == Some(MouseButton::Left)
                        && let Some((id, _, end)) = &mut this.security_text_selection
                        && id == &move_key
                    {
                        *end = move_layout
                            .index_for_position(event.position)
                            .unwrap_or_else(|index| index);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.security_text_dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.security_text_dragging = false),
            )
            .on_action(cx.listener(move |this, _: &commit_input::Copy, _, cx| {
                if let Some((id, anchor, end)) = &this.security_text_selection
                    && id == &key
                    && let Some(selected) = text
                        .get((*anchor).min(*end)..(*anchor).max(*end))
                        .filter(|value| !value.is_empty())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
                }
            }))
    }
    fn security_finding(&self, finding: &SecurityFinding, cx: &mut Context<Self>) -> gpui::Div {
        let key = format!(
            "{}:{:?}:{}:{}",
            finding.project_name,
            finding.crate_name,
            finding.dependency_name,
            finding.vulnerability.id
        );
        let expanded = self.expanded_vulnerabilities.contains(&key);
        let toggle_key = key.clone();
        let description_key = key.clone();
        let mut card = div()
            .flex()
            .flex_col()
            .rounded_md()
            .bg(rgb(0x0f172a))
            .border_l_4()
            .border_color(severity_color(finding.vulnerability.severity))
            .child(
                div()
                    .id(SharedString::from(key))
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x172033))
                    .hover(|style| style.bg(rgb(0x1e293b)))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(format!(
                                "{} {}",
                                if expanded { "▼" } else { "▶" },
                                finding.dependency_name
                            ))
                            .child(security_severity_badge(finding.vulnerability.severity, 1)),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(format!(
                                "{} · {}",
                                finding.vulnerability.id,
                                if expanded {
                                    "클릭하여 접기"
                                } else {
                                    "클릭하여 상세 보기"
                                }
                            )),
                    )
                    .child(
                        div().mt_2().text_sm().child(
                            finding
                                .vulnerability
                                .summary
                                .clone()
                                .unwrap_or_else(|| "설명 없음".into()),
                        ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_vulnerabilities.remove(&toggle_key) {
                            this.expanded_vulnerabilities.insert(toggle_key.clone());
                        }
                        cx.notify();
                    })),
            );
        if expanded {
            let vulnerability = &finding.vulnerability;
            let affected = if vulnerability.affected_versions.is_empty() {
                "제공된 영향 범위 정보 없음".to_owned()
            } else {
                vulnerability.affected_versions.join(", ")
            };
            card =
                card.child(security_finding_card(finding, cx))
                    .child(
                        div()
                            .ml_3()
                            .mr_3()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0x1e293b))
                            .text_sm()
                            .child(format!("영향받는 버전: {affected}")),
                    )
                    .child(
                        div()
                            .m_3()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0x172033))
                            .text_sm()
                            .child(div().mb_2().text_color(rgb(0x94a3b8)).child("상세 설명"))
                            .child(
                                self.selectable_description(
                                    description_key,
                                    vulnerability.details.clone().unwrap_or_else(|| {
                                        "추가 설명이 제공되지 않았습니다.".into()
                                    }),
                                    cx,
                                ),
                            ),
                    );
            if vulnerability.fixed_versions.is_empty() {
                card = card.child(
                    div()
                        .ml_3()
                        .text_sm()
                        .child("수정 버전 정보가 제공되지 않았습니다. 보안 권고를 확인하세요."),
                );
            }
        }
        card
    }
    pub(super) fn security(&self, cx: &mut Context<Self>) -> gpui::Div {
        let severity_count = |severity| {
            self.vulnerabilities
                .iter()
                .filter(|finding| finding.vulnerability.severity == severity)
                .count()
        };
        let severity_summary = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(security_severity_badge(
                Severity::Critical,
                severity_count(Severity::Critical),
            ))
            .child(security_severity_badge(
                Severity::High,
                severity_count(Severity::High),
            ))
            .child(security_severity_badge(
                Severity::Medium,
                severity_count(Severity::Medium),
            ))
            .child(security_severity_badge(
                Severity::Low,
                severity_count(Severity::Low),
            ))
            .child(security_severity_badge(
                Severity::Unknown,
                severity_count(Severity::Unknown),
            ));
        let mut project_names = Vec::new();
        for finding in &self.vulnerabilities {
            if !project_names.contains(&finding.project_name) {
                project_names.push(finding.project_name.clone());
            }
        }
        let mut findings = div().flex().flex_col().gap_3();
        for project_name in project_names {
            let project_findings = self
                .vulnerabilities
                .iter()
                .filter(|finding| finding.project_name == project_name)
                .collect::<Vec<_>>();
            let collapsed = self.collapsed_security_projects.contains(&project_name);
            let critical = project_findings
                .iter()
                .filter(|finding| finding.vulnerability.severity == Severity::Critical)
                .count();
            let high = project_findings
                .iter()
                .filter(|finding| finding.vulnerability.severity == Severity::High)
                .count();
            let header_project_name = project_name.clone();
            let mut project_group = div().flex().flex_col().gap_2().child(
                div()
                    .id(SharedString::from(format!(
                        "security-project-{project_name}"
                    )))
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x1e293b))
                    .cursor_pointer()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(format!(
                        "{} {}",
                        if collapsed { "▶" } else { "▼" },
                        project_name
                    ))
                    .child(format!(
                        "전체 {} · CRITICAL {} · HIGH {}",
                        project_findings.len(),
                        critical,
                        high
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this
                            .collapsed_security_projects
                            .remove(&header_project_name)
                        {
                            this.collapsed_security_projects
                                .insert(header_project_name.clone());
                        }
                        cx.notify();
                    })),
            );
            if !collapsed {
                for finding in project_findings {
                    project_group = project_group.child(self.security_finding(finding, cx));
                }
            }
            findings = findings.child(project_group);
        }
        let mut failures = div().flex().flex_col().gap_2();
        for failure in &self.request_failures {
            let location = failure.crate_name.as_ref().map_or_else(
                || failure.project_name.clone(),
                |crate_name| format!("{} / {crate_name}", failure.project_name),
            );
            failures = failures.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c2f16))
                    .child(format!(
                        "{} · {} · {}",
                        location, failure.dependency_name, failure.request
                    ))
                    .child(
                        div()
                            .mt_1()
                            .text_sm()
                            .text_color(rgb(0xfbbf24))
                            .child(failure.message.clone()),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_2xl().child("Security"))
            .when(
                self.security_checked && !self.vulnerabilities.is_empty(),
                |content| content.child(severity_summary),
            )
            .child(if !self.security_checked {
                div().child("Dependencies에서 최신 버전 + OSV 검사를 실행하세요.")
            } else if self.vulnerabilities.is_empty() && self.request_failures.is_empty() {
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x12352b))
                    .child("검사가 완료되었으며 발견된 취약점이 없습니다.")
            } else if self.vulnerabilities.is_empty() {
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c2f16))
                    .child("성공한 검사에서는 취약점이 없지만, 확인하지 못한 항목이 있습니다.")
            } else {
                div().child(format!(
                    "취약점 {}개가 발견되었습니다.",
                    self.vulnerabilities.len()
                ))
            })
            .when(!self.vulnerabilities.is_empty(), |content| {
                content
                    .child(div().text_xl().child("취약점 결과"))
                    .child(findings)
            })
            .when(!self.request_failures.is_empty(), |content| {
                content
                    .child(
                        div()
                            .text_xl()
                            .child(format!("검사 실패 {}건", self.request_failures.len())),
                    )
                    .child(failures)
            })
    }
}

pub(super) fn severity_rank(severity: Severity) -> u8 {
    match severity {
        Severity::Critical => 4,
        Severity::High => 3,
        Severity::Medium => 2,
        Severity::Low => 1,
        Severity::Unknown => 0,
    }
}

pub(super) fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Critical => "CRITICAL",
        Severity::High => "HIGH",
        Severity::Medium => "MEDIUM",
        Severity::Low => "LOW",
        Severity::Unknown => "UNKNOWN",
    }
}

pub(super) fn severity_color(severity: Severity) -> gpui::Rgba {
    match severity {
        Severity::Critical => rgb(0x991b1b),
        Severity::High => rgb(0xef4444),
        Severity::Medium => rgb(0xf59e0b),
        Severity::Low => rgb(0x3b82f6),
        Severity::Unknown => rgb(0x64748b),
    }
}

pub(super) fn security_severity_badge(severity: Severity, count: usize) -> gpui::Div {
    div()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(severity_color(severity))
        .text_color(rgb(0xffffff))
        .child(format!("{} {count}", severity_label(severity)))
}

pub(super) fn security_finding_card(
    finding: &SecurityFinding,
    cx: &mut Context<DepPilotView>,
) -> gpui::Div {
    let vulnerability = &finding.vulnerability;
    let location = finding.crate_name.as_ref().map_or_else(
        || finding.project_name.clone(),
        |crate_name| format!("{} / {crate_name}", finding.project_name),
    );
    let aliases = if vulnerability.aliases.is_empty() {
        "별칭 없음".to_owned()
    } else {
        vulnerability.aliases.join(", ")
    };
    let mut card = div()
        .p_3()
        .rounded_md()
        .bg(rgb(0x0f172a))
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child(format!("프로젝트 · {location}")),
        )
        .child(
            div()
                .mt_2()
                .text_sm()
                .child(format!("관련 식별자: {aliases}")),
        );
    if !vulnerability.fixed_versions.is_empty() {
        card = card.child(
            div()
                .mt_2()
                .p_3()
                .rounded_md()
                .bg(rgb(0x12352b))
                .text_color(rgb(0x86efac))
                .text_sm()
                .child(format!(
                    "수정 버전: {}",
                    vulnerability.fixed_versions.join(", ")
                )),
        );
    }
    if let Some(url) = vulnerability
        .advisory_url
        .as_ref()
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
    {
        let open_url = url.clone();
        card = card.child(
            div()
                .id(SharedString::from(format!(
                    "advisory-link-{}",
                    vulnerability.id
                )))
                .mt_1()
                .text_sm()
                .text_color(rgb(0x60a5fa))
                .cursor_pointer()
                .child("보안 권고 원문 보기 ↗")
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&open_url))),
        );
    } else {
        card = card.child(div().text_sm().child("공지 링크 없음"));
    }
    card
}
