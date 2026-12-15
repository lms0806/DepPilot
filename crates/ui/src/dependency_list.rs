use super::*;
use deppilot_core::UpdateSummary;
use gpui::{AnyElement, List, ListOffset, list};

/// Lightweight descriptors only; off-screen rows never allocate UI elements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DependencyListRow {
    Controls,
    Root(usize),
    Project {
        index: usize,
        count: usize,
        summary: UpdateSummary,
    },
    Crate(usize),
    Dependency(usize),
}

impl DependencyListRow {
    fn key(&self) -> (u8, usize) {
        match self {
            Self::Controls => (0, 0),
            Self::Root(index) => (1, *index),
            Self::Project { index, .. } => (2, *index),
            Self::Crate(index) => (3, *index),
            Self::Dependency(index) => (4, *index),
        }
    }
}

impl DepPilotView {
    fn grouped_dependency_rows(&self) -> Vec<(usize, &DependencyRow)> {
        let mut rows = self.dependencies.iter().enumerate().collect::<Vec<_>>();
        rows.sort_by_key(|(_, row)| {
            (
                self.config
                    .projects
                    .get(row.project_index)
                    .map_or((false, row.project_name.as_str()), project_root_key),
                row.project_index,
            )
        });
        rows
    }

    fn dependency_rows(&self) -> Vec<DependencyListRow> {
        let sorted = self.grouped_dependency_rows();
        let mut items = vec![DependencyListRow::Controls];
        let mut previous_root = None;
        let mut remaining = sorted.as_slice();
        while let Some((first_index, first)) = remaining.first() {
            let count = remaining
                .iter()
                .take_while(|(_, row)| row.project_index == first.project_index)
                .count();
            let (project_rows, rest) = remaining.split_at(count);
            remaining = rest;
            let root = self
                .config
                .projects
                .get(first.project_index)
                .map_or((false, first.project_name.as_str()), project_root_key);
            if previous_root != Some(root) {
                items.push(DependencyListRow::Root(*first_index));
                previous_root = Some(root);
            }
            let summary = summarize_updates(
                project_rows
                    .iter()
                    .map(|(_, row)| dependency_update_kind(row)),
            );
            items.push(DependencyListRow::Project {
                index: *first_index,
                count,
                summary,
            });
            if self
                .collapsed_dependency_projects
                .contains(&first.project_index)
            {
                continue;
            }
            let mut previous_crate = None;
            for (index, row) in project_rows {
                if self.hide_up_to_date_dependencies
                    && dependency_update_kind(row) == UpdateKind::UpToDate
                {
                    continue;
                }
                if let Some(name) = row.crate_name.as_deref()
                    && previous_crate != Some(name)
                {
                    items.push(DependencyListRow::Crate(*index));
                    previous_crate = Some(name);
                }
                items.push(DependencyListRow::Dependency(*index));
            }
        }
        items
    }

    fn refresh_dependency_list(&mut self) {
        // Controls may change height independently of the cached data rows.
        self.dependency_list_state.remeasure_items(0..1);
        if !self.dependency_list_dirty {
            return;
        }
        let items = self.dependency_rows();
        let old = &self.dependency_list_rows;
        let topology_changed =
            old.len() != items.len() || old.iter().zip(&items).any(|(a, b)| a.key() != b.key());
        if topology_changed {
            let offset = self.dependency_list_state.logical_scroll_top();
            let anchor = old.get(offset.item_ix).map(DependencyListRow::key);
            let item_ix = anchor
                .and_then(|key| items.iter().position(|item| item.key() == key))
                .unwrap_or_else(|| offset.item_ix.min(items.len().saturating_sub(1)));
            // Unknown rows need an estimated height, otherwise the first wheel
            // event can only scroll through the handful of measured rows.
            self.dependency_list_state
                .reset_with_uniform_height(items.len(), px(56.));
            self.dependency_list_state.scroll_to(ListOffset {
                item_ix,
                offset_in_item: offset.offset_in_item,
            });
        } else {
            for (index, (before, after)) in old.iter().zip(&items).enumerate() {
                if before != after {
                    self.dependency_list_state
                        .remeasure_items(index..index.saturating_add(1));
                }
            }
        }
        self.dependency_list_rows = items;
        self.dependency_list_dirty = false;
        // Approval, errors, exact-version controls and language can change its height.
        self.dependency_list_state.remeasure_items(0..1);
    }

    pub(super) fn dependency_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        self.refresh_dependency_list();
        let rows: List = list(
            self.dependency_list_state.clone(),
            cx.processor(|this, index, _, cx| this.render_dependency_list_row(index, cx)),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(rows.flex_1())
    }

    fn render_dependency_list_row(&self, item_index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.dependency_list_rows.get(item_index) else {
            return div().into_any_element();
        };
        if item == &DependencyListRow::Controls {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .child(self.dependency_controls(cx).pb_4())
                .into_any_element();
        }
        let index = item.key().1;
        let Some(row) = self.dependencies.get(index) else {
            return div().into_any_element();
        };
        let content = match item {
            DependencyListRow::Root(_) => self.dependency_root_header(row).into_any_element(),
            DependencyListRow::Project { count, summary, .. } => self
                .dependency_project_header(row, *count, summary, cx)
                .into_any_element(),
            DependencyListRow::Crate(_) => div()
                .ml_3()
                .mt_2()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x172033))
                .text_color(rgb(0xc4b5fd))
                .text_sm()
                .whitespace_nowrap()
                .overflow_hidden()
                .child(i18n::text(format!(
                    "크레이트 · {}",
                    row.crate_name.as_deref().unwrap_or_default()
                )))
                .into_any_element(),
            DependencyListRow::Dependency(_) => {
                self.dependency_item(index, row, cx).into_any_element()
            }
            DependencyListRow::Controls => div().into_any_element(),
        };
        div().pb_1().child(content).into_any_element()
    }

    fn dependency_root_header(&self, row: &DependencyRow) -> gpui::Div {
        let project = self.config.projects.get(row.project_index);
        let name = project.map_or(row.project_name.as_str(), project_root_name);
        let remote = project.is_some_and(|project| project.ssh.is_some());
        div()
            .mt_4()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x0f172a))
            .border_l_4()
            .border_color(rgb(0x3b82f6))
            .text_color(rgb(0xe2e8f0))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(if remote {
                format!("SSH · {name}")
            } else {
                name.to_owned()
            })
    }

    fn dependency_project_header(
        &self,
        row: &DependencyRow,
        count: usize,
        summary: &UpdateSummary,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let project_index = row.project_index;
        let collapsed = self.collapsed_dependency_projects.contains(&project_index);
        let mut badges = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .child(i18n::text(format!("전체 {count}")));
        for (label, count, color) in [
            ("MAJOR", summary.major, 0xef4444),
            ("MINOR", summary.minor, 0xf59e0b),
            ("PATCH", summary.patch, 0x22c55e),
            ("PRE", summary.pre_release, 0xa78bfa),
        ] {
            if count > 0 {
                badges = badges.child(update_count_badge(label, count, rgb(color)));
            }
        }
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
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(i18n::text(format!(
                        "{} {}",
                        if collapsed { "▶" } else { "▼" },
                        row.project_name
                    ))),
            )
            .child(badges)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.dependency_list_dirty = true;
                if !this.collapsed_dependency_projects.remove(&project_index) {
                    this.collapsed_dependency_projects.insert(project_index);
                }
                cx.notify();
            }))
    }

    fn dependency_item(
        &self,
        index: usize,
        row: &DependencyRow,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let key = dependency_selection_key(row);
        let selected = self.selected_dependencies.contains(&key);
        let badge = match dependency_update_kind(row) {
            UpdateKind::Major => Some(("MAJOR", rgb(0xef4444))),
            UpdateKind::Minor => Some(("MINOR", rgb(0xf59e0b))),
            UpdateKind::Patch => Some(("PATCH", rgb(0x22c55e))),
            UpdateKind::PreRelease => Some(("PRE", rgb(0xa78bfa))),
            _ => None,
        };
        let versions = dependency_version_columns(
            row.dependency
                .current_version
                .as_deref()
                .unwrap_or("lock 없음"),
            row.latest.as_deref().unwrap_or("확인 전"),
            badge,
        );
        div()
            .id(("dependency", index))
            .flex()
            .justify_between()
            .items_center()
            .p_3()
            .bg(rgb(if selected { 0x1e3a5f } else { 0x111827 }))
            .border_b_1()
            .border_color(rgb(0x334155))
            .when(!self.work.operation.is_busy(), |control| {
                control
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x1e293b)))
            })
            .when(self.work.operation.is_busy(), |control| {
                control.cursor_default()
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(if selected { "☑" } else { "☐" })
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(i18n::text(format!(
                                "{} ({})",
                                row.dependency.name,
                                ecosystem(row.dependency.ecosystem)
                            ))),
                    ),
            )
            .child(versions)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.work.operation.is_busy() {
                    return;
                }
                if !this.selected_dependencies.remove(&key) {
                    this.selected_dependencies.insert(key.clone());
                }
                this.work.operation.dismiss_confirmation();
                cx.notify();
            }))
    }
}

#[cfg(test)]
#[path = "../tests/unit/dependency_list_test.rs"]
mod tests;
