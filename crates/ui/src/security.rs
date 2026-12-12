use super::*;
use deppilot_services::dependency_paths;
use deppilot_services::security::https_advisory_url;
use std::ops::Sub;

impl DepPilotView {
    fn load_dependency_paths(
        &mut self,
        finding: SecurityFinding,
        key: String,
        cx: &mut Context<Self>,
    ) {
        self.dependency_path_result = None;
        let Some(project) = self
            .config
            .projects
            .iter()
            .find(|project| project.id == finding.project_id)
        else {
            return;
        };
        let root = project.path.clone();
        let source = project.ssh.clone();
        let cargo = finding.vulnerability.id.starts_with("RUSTSEC-")
            || self.dependencies.iter().any(|row| {
                row.project_id == finding.project_id
                    && row.dependency.name == finding.dependency_name
                    && row.dependency.ecosystem == Ecosystem::Cargo
            });
        let task = cx.background_executor().spawn(async move {
            let version = finding.current_version.as_deref().unwrap_or("");
            if let Some(source) = source {
                return dependency_paths::query_remote(
                    &source,
                    &finding.dependency_name,
                    version,
                    cargo,
                );
            }
            dependency_paths::query(&root, &finding.dependency_name, version, cargo)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if this.expanded_vulnerabilities.contains(&key) {
                    this.dependency_path_result = Some((key, result));
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn security_split_panel(
        &self,
        findings: gpui::Div,
        viewport_height: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let panel_height = viewport_height.sub(px(300.)).max(px(220.));
        let selected = self.vulnerabilities.iter().find(|finding| {
            self.expanded_vulnerabilities.contains(&format!(
                "{}:{:?}:{}:{}:{:?}",
                finding.project_id,
                finding.crate_name,
                finding.dependency_name,
                finding.vulnerability.id,
                finding.current_version
            ))
        });
        let detail = selected.map_or_else(
            || div().p_6().flex().flex_col().gap_2()
                .child(div().text_xl().child(i18n::text("취약점 상세")))
                .child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text("왼쪽 목록에서 취약점을 선택하세요. 영향 범위, 수정 버전과 보안 권고를 여기서 확인할 수 있습니다."))),
            |finding| self.security_finding(finding, true, cx),
        );
        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap_4()
            .items_start()
            .child(
                div()
                    .id("security-findings-list")
                    .flex_1()
                    .min_w(px(300.))
                    .h(panel_height)
                    .overflow_y_scroll()
                    .flex_shrink_0()
                    .child(findings),
            )
            .child(
                div()
                    .id(SharedString::from(selected.map_or_else(
                        || "security-detail-empty".to_owned(),
                        |finding| {
                            format!(
                                "security-detail-{}-{:?}-{}-{}-{:?}",
                                finding.project_id,
                                finding.crate_name,
                                finding.dependency_name,
                                finding.vulnerability.id,
                                finding.current_version
                            )
                        },
                    )))
                    .flex_1()
                    .min_w(px(300.))
                    .h(panel_height)
                    .overflow_y_scroll()
                    .flex_shrink_0()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(0x111827))
                    .border_1()
                    .border_color(rgb(0x334155))
                    .child(detail),
            )
    }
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
                    window.focus(&this.security_text_focus, cx);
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
    fn security_finding(
        &self,
        finding: &SecurityFinding,
        details: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let key = format!(
            "{}:{:?}:{}:{}:{:?}",
            finding.project_id,
            finding.crate_name,
            finding.dependency_name,
            finding.vulnerability.id,
            finding.current_version
        );
        let expanded = self.expanded_vulnerabilities.contains(&key);
        let toggle_key = key.clone();
        let selected_finding = finding.clone();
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
                            .child(i18n::text(format!(
                                "{} {} · {}",
                                if expanded { "●" } else { "○" },
                                finding.dependency_name,
                                finding
                                    .current_version
                                    .as_deref()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| i18n::text("알 수 없음"))
                            )))
                            .child(security_severity_badge(finding.vulnerability.severity, 1)),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(i18n::text(format!(
                                "{} · {}",
                                finding.vulnerability.id,
                                if expanded {
                                    "선택됨"
                                } else {
                                    "상세 보기 →"
                                }
                            ))),
                    )
                    .child(div().mt_2().text_sm().child(i18n::advisory_summary(
                        finding.vulnerability.summary.as_deref(),
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.expanded_vulnerabilities.clear();
                        this.expanded_vulnerabilities.insert(toggle_key.clone());
                        this.security_text_selection = None;
                        this.load_dependency_paths(
                            selected_finding.clone(),
                            toggle_key.clone(),
                            cx,
                        );
                        cx.notify();
                    })),
            );
        if details {
            card = div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xl().child(format!(
                                "{} · {}",
                                finding.dependency_name,
                                finding
                                    .current_version
                                    .as_deref()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| i18n::text("알 수 없음"))
                            )))
                        .child(Self::button("닫기").on_click(cx.listener(|this, _, _, cx| {
                            this.expanded_vulnerabilities.clear();
                            this.security_text_selection = None;
                            cx.notify();
                        }))),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x94a3b8))
                        .child(finding.vulnerability.id.clone()),
                )
                .child(div().child(i18n::advisory_summary(
                    finding.vulnerability.summary.as_deref(),
                )));
            let vulnerability = &finding.vulnerability;
            let path_text = match &self.dependency_path_result {
                Some((id, Ok(paths))) if id == &description_key => paths.clone(),
                Some((id, Err(error))) if id == &description_key => {
                    format!("{}: {error}", i18n::text("경로 조회 실패"))
                }
                _ => i18n::text("의존 경로를 불러오는 중..."),
            };
            card = card.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x1e293b))
                    .child(
                        div()
                            .mb_2()
                            .text_sm()
                            .text_color(rgb(0x94a3b8))
                            .child(i18n::text("이 버전을 사용하는 라이브러리")),
                    )
                    .child(div().text_sm().child(self.selectable_description(
                        format!("dependency-paths-{description_key}"),
                        i18n::diagnostic(path_text),
                        cx,
                    ))),
            );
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
                            .child(i18n::text(format!("영향받는 버전: {affected}"))),
                    )
                    .child(
                        div()
                            .m_3()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0x172033))
                            .text_sm()
                            .child(
                                div()
                                    .mb_2()
                                    .text_color(rgb(0x94a3b8))
                                    .child(i18n::text("상세 설명")),
                            )
                            .child(self.selectable_description(
                                description_key,
                                vulnerability.details.clone().unwrap_or_else(|| {
                                    i18n::text("추가 설명이 제공되지 않았습니다.")
                                }),
                                cx,
                            )),
                    );
            if vulnerability.fixed_versions.is_empty() {
                card = card.child(div().ml_3().text_sm().child(i18n::text(
                    "수정 버전 정보가 제공되지 않았습니다. 보안 권고를 확인하세요.",
                )));
            }
        }
        card
    }
    pub(super) fn security(
        &self,
        viewport_height: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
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
        let mut projects = Vec::new();
        for finding in &self.vulnerabilities {
            if !projects.iter().any(|(id, _)| id == &finding.project_id) {
                projects.push((finding.project_id.clone(), finding.project_name.clone()));
            }
        }
        let mut findings = div().flex().flex_col().gap_3();
        for (project_id, project_name) in projects {
            let project_findings = self
                .vulnerabilities
                .iter()
                .filter(|finding| finding.project_id == project_id)
                .collect::<Vec<_>>();
            let collapsed = self.collapsed_security_projects.contains(&project_id);
            let critical = project_findings
                .iter()
                .filter(|finding| finding.vulnerability.severity == Severity::Critical)
                .count();
            let high = project_findings
                .iter()
                .filter(|finding| finding.vulnerability.severity == Severity::High)
                .count();
            let header_project_id = project_id.clone();
            let mut project_group = div().flex().flex_col().gap_2().child(
                div()
                    .id(SharedString::from(format!("security-project-{project_id}")))
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x1e293b))
                    .cursor_pointer()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(i18n::text(format!(
                        "{} {}",
                        if collapsed { "▶" } else { "▼" },
                        project_name
                    )))
                    .child(i18n::text(format!(
                        "전체 {} · CRITICAL {} · HIGH {}",
                        project_findings.len(),
                        critical,
                        high
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed_security_projects.remove(&header_project_id) {
                            this.collapsed_security_projects
                                .insert(header_project_id.clone());
                        }
                        cx.notify();
                    })),
            );
            if !collapsed {
                for finding in project_findings {
                    project_group = project_group.child(self.security_finding(finding, false, cx));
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
                    .child(i18n::text(format!(
                        "{} · {} · {}",
                        location, failure.dependency_name, failure.request
                    )))
                    .child(
                        div()
                            .mt_1()
                            .text_sm()
                            .text_color(rgb(0xfbbf24))
                            .child(i18n::diagnostic(&failure.message)),
                    ),
            );
        }
        let skipped_checks = self
            .scan_checks
            .iter()
            .filter_map(|check| {
                if let ScanStatus::Skipped { reason } = &check.status {
                    Some((check, reason))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        let mut skipped = div().flex().flex_col().gap_2();
        for (check, reason) in &skipped_checks {
            let dependency = check
                .dependency
                .as_ref()
                .map_or("", |identity| identity.name.as_str());
            skipped = skipped.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x4c2f16))
                    .child(i18n::text(format!(
                        "{} · {} · {}",
                        check.project_name, dependency, check.request
                    )))
                    .child(div().mt_1().text_sm().child(i18n::text(reason.as_str()))),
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
                div().child(i18n::text(
                    "Dependencies에서 최신 버전 + OSV 검사를 실행하세요.",
                ))
            } else if self.vulnerabilities.is_empty()
                && self.request_failures.is_empty()
                && skipped_checks.is_empty()
            {
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x12352b))
                    .child(i18n::text("검사가 완료되었으며 발견된 취약점이 없습니다."))
            } else if self.vulnerabilities.is_empty() {
                div().p_3().rounded_md().bg(rgb(0x4c2f16)).child(i18n::text(
                    "성공한 검사에서는 취약점이 없지만, 확인하지 못한 항목이 있습니다.",
                ))
            } else {
                div().child(i18n::text(format!(
                    "취약점 {}개가 발견되었습니다.",
                    self.vulnerabilities.len()
                )))
            })
            .when(!self.vulnerabilities.is_empty(), |content| {
                content
                    .child(div().text_xl().child(i18n::text("취약점 결과")))
                    .child(self.security_split_panel(findings, viewport_height, cx))
            })
            .when(!self.request_failures.is_empty(), |content| {
                content
                    .child(div().text_xl().child(i18n::text(format!(
                        "검사 실패 {}건",
                        self.request_failures.len()
                    ))))
                    .child(failures)
            })
            .when(!skipped_checks.is_empty(), |content| {
                content
                    .child(div().text_xl().child(i18n::text("생략된 검사")))
                    .child(skipped)
            })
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
        .child(i18n::text(format!("{} {count}", severity_label(severity))))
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
                .child(i18n::text(format!("프로젝트 · {location}"))),
        )
        .child(
            div()
                .mt_2()
                .text_sm()
                .child(i18n::text(format!("관련 식별자: {aliases}"))),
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
                .child(i18n::text(format!(
                    "수정 버전: {}",
                    vulnerability.fixed_versions.join(", ")
                ))),
        );
    }
    if let Some(url) = vulnerability
        .advisory_url
        .as_deref()
        .and_then(https_advisory_url)
    {
        let open_url = url;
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
                .child(i18n::text("보안 권고 원문 보기 ↗"))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&open_url))),
        );
    } else {
        card = card.child(div().text_sm().child(i18n::text("공지 링크 없음")));
    }
    card
}
