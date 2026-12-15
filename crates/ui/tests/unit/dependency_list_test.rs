use super::*;
use deppilot_core::{Dependency, DependencyKind};
use gpui::{
    ListOffset, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, size,
};
use std::{hint::black_box, time::Instant};

fn fixture(count: usize, cx: &mut Context<DepPilotView>) -> DepPilotView {
    let mut config = AppConfig::default();
    config.settings.auto_scan = false;
    let mut view = DepPilotView::with_config(config, PathBuf::new(), String::new(), cx);
    view.page = Page::Dependencies;
    for index in 0..count {
        let project_index = index / 100;
        if index % 100 == 0 {
            view.config.projects.push(RegisteredProject {
                id: format!("project-{project_index}"),
                name: format!("project-{project_index}"),
                path: PathBuf::from(format!("fixture/{project_index}")),
                enabled: true,
                detected_from: Some("fixture-root".into()),
                ssh: None,
            });
        }
        view.dependencies.push(DependencyRow {
            project_id: format!("project-{project_index}"),
            project_index,
            project_name: format!("project-{project_index}"),
            crate_name: None,
            manifest_path: None,
            cargo_workspace: false,
            latest: Some("2.0.0".into()),
            dependency: Dependency {
                name: format!("package-{index}"),
                ecosystem: Ecosystem::Npm,
                requirement: "^1.0.0".into(),
                current_version: Some("1.0.0".into()),
                kind: DependencyKind::Direct,
            },
        });
    }
    view
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn scrolling_renders_other_projects_and_keeps_selection(cx: &mut TestAppContext) {
    let window = cx.open_window(size(px(1440.), px(900.)), |_, cx| fixture(10_000, cx));
    let view = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    let list = view.update(cx, |view, _| view.dependency_list_state.clone());
    assert!(list.bounds_for_item(3).is_some());
    assert!(list.bounds_for_item(500).is_none());
    let position = list.viewport_bounds().center();
    visual.simulate_mouse_move(position, None, Modifiers::default());
    for _ in 0..15 {
        visual.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
            ..Default::default()
        });
        draw(&mut visual);
    }
    assert!(list.logical_scroll_top().item_ix > 3);
    let (last, expected_key) = view.update(cx, |view, _| {
        let last = view.dependency_list_rows.len().saturating_sub(1);
        (
            last,
            dependency_selection_key(view.dependencies.last().unwrap()),
        )
    });
    list.scroll_to(ListOffset {
        item_ix: last,
        offset_in_item: px(0.),
    });
    draw(&mut visual);
    assert!(list.logical_scroll_top().item_ix > 9_000);
    let bounds = list
        .bounds_for_item(last)
        .expect("last project is rendered");
    visual.simulate_click(bounds.center(), Modifiers::default());
    view.update(cx, |view, _| {
        assert!(view.selected_dependencies.contains(&expected_key))
    });
    list.scroll_to(ListOffset::default());
    draw(&mut visual);
    assert_eq!(list.logical_scroll_top().item_ix, 0);
    view.update(cx, |view, _| {
        assert_eq!(view.dependencies.len(), 10_000);
        assert!(view.selected_dependencies.contains(&expected_key));
        assert_eq!(
            view.dependencies.last().unwrap().latest.as_deref(),
            Some("2.0.0")
        );
    });
    visual.simulate_resize(size(px(1000.), px(650.)));
    draw(&mut visual);
}

#[gpui::test]
fn collapse_filter_and_refresh_preserve_the_complete_data(cx: &mut TestAppContext) {
    let window = cx.open_window(size(px(1440.), px(900.)), |_, cx| fixture(200, cx));
    let view = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    let header = view.update(cx, |view, _| {
        view.dependency_list_state.bounds_for_item(2).unwrap()
    });
    visual.simulate_click(header.center(), Modifiers::default());
    draw(&mut visual);
    view.update(cx, |view, _| {
        assert!(view.collapsed_dependency_projects.contains(&0));
        assert!(!view.dependency_list_rows.iter().any(|item| matches!(item, DependencyListRow::Dependency(index) if *index < 100)));
        assert_eq!(view.dependencies.len(), 200);
        view.collapsed_dependency_projects.clear();
        view.dependencies[0].latest = Some("1.0.0".into());
        view.dependencies[1].crate_name = Some("member".into());
        view.dependencies[2].crate_name = Some("member".into());
        view.selected_dependencies.insert(dependency_selection_key(&view.dependencies[0]));
        view.toggle_hide_up_to_date();
        view.refresh_dependency_list();
        assert!(!view.dependency_list_rows.contains(&DependencyListRow::Dependency(0)));
        assert_eq!(view.selected_dependencies.len(), 0);
        assert_eq!(view.dependency_list_rows.iter().filter(|item| matches!(item, DependencyListRow::Crate(_))).count(), 1);
        assert!(view.dependency_list_rows.iter().any(|item| matches!(item, DependencyListRow::Project { count: 100, summary, .. } if summary.major == 99)));
        view.dependency_list_dirty = true;
        view.dependencies.clear();
    });
    draw(&mut visual);
    view.update(cx, |view, _| {
        assert_eq!(view.dependency_list_rows, vec![DependencyListRow::Controls]);
        assert_eq!(view.dependency_list_state.item_count(), 1);
    });
}

#[gpui::test]
fn roots_stay_separate_and_reordered_rows_use_original_selection_indices(cx: &mut TestAppContext) {
    let view = cx.new(|cx| fixture(300, cx));
    view.update(cx, |view, _| {
        let local_root = view.config.projects[0].detected_from.clone();
        let remote = SshProject {
            root_group: local_root,
            session_name: "fixture".into(),
            port: 22,
            username: "user".into(),
            private_key: None,
            host: "fixture.invalid".into(),
            path: "/app".into(),
        };
        view.config.projects[1].ssh = Some(remote);
        view.dependencies.reverse();
        view.refresh_dependency_list();
        assert_eq!(
            view.dependency_list_rows
                .iter()
                .filter(|item| matches!(item, DependencyListRow::Root(_)))
                .count(),
            2
        );
        let indices = view
            .dependency_list_rows
            .iter()
            .filter_map(|item| match item {
                DependencyListRow::Dependency(index) => Some(*index),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(indices.len(), 300);
        assert_eq!(view.dependencies[indices[0]].project_index, 0);
        assert_eq!(view.dependencies[*indices.last().unwrap()].project_index, 1);
        let key = dependency_selection_key(&view.dependencies[indices[0]]);
        assert_eq!(key.project_id, "project-0");
        let previous = view.dependency_list_state.logical_scroll_top();
        view.refresh_dependency_list();
        assert_eq!(view.dependency_list_state.logical_scroll_top(), previous);
    });
}

#[gpui::test]
fn toolbar_keeps_its_original_layout_when_rendered_as_a_list_item(cx: &mut TestAppContext) {
    use gpui::{Bounds, Pixels};
    use std::{cell::RefCell, rc::Rc};

    struct ToolbarProbe {
        view: Entity<DepPilotView>,
        standalone: bool,
        captured: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    }
    impl Render for ToolbarProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let captured = Rc::clone(&self.captured);
            if self.standalone {
                let view = self.view.clone();
                list(
                    ListState::new(1, ListAlignment::Top, px(160.)),
                    move |_, _, cx| {
                        let captured = Rc::clone(&captured);
                        view.update(cx, |view, cx| {
                            view.dependency_controls(cx)
                                .pb_4()
                                .on_children_prepainted(move |bounds, _, _| {
                                    *captured.borrow_mut() = bounds;
                                })
                                .into_any_element()
                        })
                    },
                )
                .size_full()
                .into_any_element()
            } else {
                self.view.update(cx, |view, cx| {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(view.dependency_controls(cx).on_children_prepainted(
                            move |bounds, _, _| {
                                *captured.borrow_mut() = bounds;
                            },
                        ))
                        .into_any_element()
                })
            }
        }
    }
    let view = cx.new(|cx| fixture(200, cx));
    for width in [1182., 742.] {
        let captured = Rc::new(RefCell::new(Vec::new()));
        let window = cx.open_window(size(px(width), px(900.)), |_, _| ToolbarProbe {
            view: view.clone(),
            standalone: false,
            captured: Rc::clone(&captured),
        });
        let probe = window.root(cx).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        let original = *captured.borrow().first().unwrap();
        probe.update(cx, |probe, _| probe.standalone = true);
        draw(&mut visual);
        assert_eq!(
            *captured.borrow().first().unwrap(),
            original,
            "toolbar at width {width}"
        );
    }
}

#[gpui::test]
#[ignore = "manual release benchmark"]
fn dependency_list_refresh_benchmark(cx: &mut TestAppContext) {
    for count in [1_000, 10_000] {
        let view = cx.new(|cx| fixture(count, cx));
        view.update(cx, |view, _| {
            for _ in 0..10 {
                view.refresh_dependency_list();
            }
            for sample in 0..5 {
                let start = Instant::now();
                for _ in 0..100 {
                    view.refresh_dependency_list();
                    black_box(&view.dependency_list_rows);
                }
                println!(
                    "BENCH count={count} sample={sample} ns_per_refresh={}",
                    start.elapsed().as_nanos() / 100
                );
            }
        });
    }
}

#[gpui::test]
fn cached_rows_are_reused_until_inputs_change(cx: &mut TestAppContext) {
    let view = cx.new(|cx| fixture(200, cx));
    view.update(cx, |view, _| {
        view.refresh_dependency_list();
        assert!(!view.dependency_list_dirty);
        let allocation = view.dependency_list_rows.as_ptr();
        view.status = "unrelated status change".into();
        view.refresh_dependency_list();
        assert_eq!(allocation, view.dependency_list_rows.as_ptr());
        assert_eq!(view.dependency_list_rows, view.dependency_rows());

        view.toggle_hide_up_to_date();
        assert!(view.dependency_list_dirty);
        view.refresh_dependency_list();
        assert!(!view.dependency_list_dirty);
        assert_eq!(view.dependency_list_rows, view.dependency_rows());

        view.dependencies[0].latest = Some("1.0.0".into());
        view.dependency_list_dirty = true;
        view.refresh_dependency_list();
        assert!(
            !view
                .dependency_list_rows
                .contains(&DependencyListRow::Dependency(0))
        );
        assert_eq!(view.dependency_list_rows, view.dependency_rows());

        view.collapsed_dependency_projects.insert(1);
        view.dependency_list_dirty = true;
        view.refresh_dependency_list();
        assert_eq!(view.dependency_list_rows, view.dependency_rows());
    });
}
