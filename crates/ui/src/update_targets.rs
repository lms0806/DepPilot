use super::*;
use deppilot_services::update_target::{self, LiveTargetBackend, UpdateTarget};
use std::collections::BTreeMap;

impl DepPilotView {
    pub(super) fn prepare_upgrade(&mut self, cx: &mut Context<Self>) {
        if self.work.operation.is_busy() {
            return;
        }
        let rows = self
            .dependencies
            .iter()
            .filter(|row| {
                self.selected_dependencies
                    .contains(&dependency_selection_key(row))
            })
            .cloned()
            .collect::<Vec<_>>();
        if rows.is_empty() {
            self.status = "업데이트할 라이브러리를 먼저 선택하세요".into();
            return;
        }
        let target = self.update_target;
        let exact = self.target_version_input.read(cx).text().trim().to_owned();
        let projects = self.config.projects.clone();
        self.work.prepared_upgrade_plans.clear();
        self.work.prepared_exact_version.clone_from(&exact);
        if !self.start_operation(OperationKind::UpdatePlanning) {
            return;
        }
        self.status = i18n::text("업데이트 목표 버전 확인 중...");
        let task = cx
            .background_executor()
            .spawn(async move { prepare_plans(&rows, &projects, target, &exact) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.work.operation.finish();
                match result {
                    Ok(plans) => {
                        this.work.prepared_upgrade_plans = plans;
                        this.work.operation.request_confirmation();
                        this.status = i18n::text("목표 버전을 확인하고 업데이트 실행을 승인하세요");
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn update_target_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut controls = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(i18n::text("업데이트 목표"));
        let mut choices = div().flex().flex_wrap().gap_2();
        for (target, label) in [
            (UpdateTarget::Latest, "최신 버전"),
            (UpdateTarget::Patch, "PATCH만"),
            (UpdateTarget::Minor, "MINOR까지"),
            (UpdateTarget::Exact, "지정 버전"),
            (UpdateTarget::Security, "취약점 수정 버전"),
        ] {
            choices = choices.child(
                Self::button_enabled(label, !self.work.operation.is_busy())
                    .bg(rgb(if self.update_target == target {
                        0x2563eb
                    } else {
                        0x1e293b
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.work.operation.is_busy() {
                            this.update_target = target;
                            this.work.prepared_upgrade_plans.clear();
                            this.work.operation.dismiss_confirmation();
                            cx.notify();
                        }
                    })),
            );
        }
        controls = controls.child(choices);
        if self.update_target == UpdateTarget::Exact {
            controls = controls
                .child(div().w(px(320.)).child(self.target_version_input.clone()))
                .child(i18n::text(
                    "선택한 모든 패키지에 같은 지정 버전을 적용합니다",
                ));
        }
        controls.child(div().text_sm().text_color(rgb(0x94a3b8)).child(i18n::text(
            match self.update_target {
                UpdateTarget::Latest => "최신 버전은 기존 ^·~·고정 버전 표기를 유지합니다",
                UpdateTarget::Patch => "현재 MAJOR·MINOR 내 가장 높은 안정 버전으로 고정합니다",
                UpdateTarget::Minor => "현재 MAJOR 내 가장 높은 안정 버전으로 고정합니다 (0.x도 MAJOR 기준)",
                UpdateTarget::Exact => "현재보다 높은 공개 버전을 입력하세요. 시험판도 지정할 수 있으며 해당 버전으로 고정합니다",
                UpdateTarget::Security => "공개된 안정 수정 후보 중 OSV 재검사에서 취약점이 없는 최소 버전으로 고정합니다",
            }
        )))
    }

    pub(super) fn upgrade_preview(&self) -> gpui::Div {
        let mut preview = div().flex().flex_col().gap_1().p_3().bg(rgb(0x172033));
        for plan in &self.work.prepared_upgrade_plans {
            for update in &plan.updates {
                preview = preview.child(format!(
                    "{}{} · {} · {} → {}{}",
                    if plan.project.ssh.is_some() {
                        "SSH · "
                    } else {
                        ""
                    },
                    plan.project.name,
                    update.name,
                    update.current_version.as_deref().unwrap_or("?"),
                    update.version,
                    if update.pin_version {
                        i18n::text(" (고정)")
                    } else {
                        String::new()
                    }
                ));
            }
        }
        preview
    }
}

fn prepare_plans(
    rows: &[DependencyRow],
    projects: &[RegisteredProject],
    target: UpdateTarget,
    exact: &str,
) -> Result<Vec<ProjectUpgradePlan>, String> {
    let mut grouped = BTreeMap::<usize, Vec<_>>::new();
    for row in rows {
        let update = update_target::resolve(row, target, exact, &LiveTargetBackend)?;
        grouped.entry(row.project_index).or_default().push(update);
    }
    grouped
        .into_iter()
        .map(|(index, updates)| {
            let project = projects
                .get(index)
                .ok_or("선택한 프로젝트를 찾을 수 없습니다")?;
            UpdatePlanner::prepare(index, project.clone(), updates)
        })
        .collect()
}
