use super::*;
use gpui::TestAppContext;
use std::{env, fs};

struct SelectionConfig(PathBuf);
impl SelectionConfig {
    fn new() -> Self {
        Self(env::temp_dir().join(format!("deppilot-selection-{}.json", new_project_id())))
    }
}
impl Drop for SelectionConfig {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("json.tmp"));
    }
}
fn selection_fixture(path: &Path, cx: &mut Context<DepPilotView>) -> DepPilotView {
    let mut config = AppConfig::default();
    config.settings.auto_scan = false;
    let mut view = DepPilotView::with_config(config, path.to_owned(), String::new(), cx);
    let mut first = project("melog-root", "missing-selection-fixture/root");
    first.name = "melog".into();
    first.detected_from = Some("melog".into());
    let mut second = project("melog-backend", "missing-selection-fixture/backend");
    second.name = "backend".into();
    second.detected_from = Some("melog".into());
    view.config.projects = vec![first, second];
    view.selected_projects = HashSet::from([1]);
    view.selected_project = Some(1);
    view.save_project_selection();
    view
}

#[gpui::test]
fn automatic_scan_does_not_reselect_deselected_projects_or_overwrite_saved_selection(
    cx: &mut TestAppContext,
) {
    let path = SelectionConfig::new();
    let view = cx.new(|cx| selection_fixture(&path.0, cx));
    view.update(cx, |view, cx| {
        view.run_auto_check(cx);
        assert_eq!(view.selected_projects, HashSet::from([1]));
        assert_eq!(view.selected_project, Some(1));
        // Any subsequent selection save must not persist the automatic scan targets.
        view.save_project_selection();
    });
    let saved = AppConfig::load(&path.0).unwrap();
    assert_eq!(
        saved.selected_project_ids,
        HashSet::from(["melog-backend".into()])
    );
    assert_eq!(saved.active_project_id.as_deref(), Some("melog-backend"));
    let restored = cx.new(|cx| DepPilotView::with_config(saved, path.0.clone(), String::new(), cx));
    restored.read_with(cx, |view, _| {
        assert_eq!(view.selected_projects, HashSet::from([1]));
        assert_eq!(view.selected_project, Some(1));
    });
}

#[gpui::test]
fn empty_scan_selection_stays_empty_while_git_target_can_be_restored(cx: &mut TestAppContext) {
    let path = SelectionConfig::new();
    let view = cx.new(|cx| selection_fixture(&path.0, cx));
    view.update(cx, |view, cx| {
        view.selected_projects.clear();
        view.selected_project = Some(0);
        view.save_project_selection();
        view.run_auto_check(cx);
        assert!(
            view.selected_projects.is_empty(),
            "Automatic scan must not change an explicitly empty selection"
        );
        assert!(
            !view.work.operation.is_busy(),
            "An empty selection must not start an automatic scan"
        );
        assert_eq!(view.selected_project, Some(0));
        view.save_project_selection();
    });
    let saved = AppConfig::load(&path.0).unwrap();
    assert!(
        saved.selected_project_ids.is_empty(),
        "No projects should be selected after reload"
    );
    let restored = cx.new(|cx| DepPilotView::with_config(saved, path.0.clone(), String::new(), cx));
    restored.read_with(cx, |view, _| {
        assert!(
            view.selected_projects.is_empty(),
            "Restoring a Git target must not select it for scans"
        );
        assert_eq!(view.selected_project, Some(0));
    });
}

#[gpui::test]
fn automatic_checks_do_not_bring_unselected_ssh_projects_back_into_scan_results(
    cx: &mut TestAppContext,
) {
    let path = SelectionConfig::new();
    let view = cx.new(|cx| selection_fixture(&path.0, cx));
    view.update(cx, |view, _| {
        view.config.projects.first_mut().unwrap().ssh = Some(SshProject {
            root_group: Some("remote-root".into()),
            session_name: "remote".into(),
            host: "fixture.invalid".into(),
            // Fail locally before connecting if an unselected remote is scanned by mistake.
            port: 0,
            username: "user".into(),
            private_key: None,
            path: "/app".into(),
        });
        view.save_project_selection();
    });
    for _ in 0..3 {
        view.update(cx, |view, cx| view.run_auto_check(cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.scanned_project_ids,
                HashSet::from(["melog-backend".into()])
            );
            assert_eq!(view.selected_projects, HashSet::from([1]));
            assert_eq!(view.config.projects.len(), 2);
            assert_eq!(
                view.config
                    .projects
                    .iter()
                    .filter(|p| p.ssh.is_some())
                    .count(),
                1
            );
            assert!(
                !view.work.operation.is_busy(),
                "An empty local scan should finish without contacting registries"
            );
        });
    }
}

#[test]
fn ssh_sessions_do_not_share_root_identity_with_local_projects_or_other_sessions() {
    use deppilot_storage::config::SshProject;
    let local = project("local", "local");
    let mut remote = project("ssh-one", "/srv/app");
    remote.ssh = Some(SshProject {
        root_group: None,
        session_name: local.name.clone(),
        host: "server".into(),
        path: "/srv/app".into(),
        port: 22,
        username: "user".into(),
        private_key: None,
    });
    assert_eq!(project_root_name(&local), project_root_name(&remote));
    assert_ne!(project_root_key(&local), project_root_key(&remote));
    let mut other = remote.clone();
    other.id = "ssh-two".into();
    assert_ne!(project_root_key(&remote), project_root_key(&other));
}

fn project(id: &str, path: &str) -> RegisteredProject {
    RegisteredProject {
        ssh: None,
        id: id.into(),
        name: "same-name".into(),
        path: path.into(),
        enabled: true,
        detected_from: None,
    }
}

#[test]
fn completed_update_follows_identity_after_reordering() {
    let completed = project("one", "first");
    let projects = vec![project("two", "second"), completed.clone()];
    assert_eq!(registered_project_index(&projects, &completed), Some(1));
}

#[test]
fn completed_update_ignores_removed_replaced_or_relocated_registration() {
    let completed = project("one", "first");
    assert_eq!(registered_project_index(&[], &completed), None);
    assert_eq!(
        registered_project_index(&[project("two", "first")], &completed),
        None
    );
    assert_eq!(
        registered_project_index(&[project("one", "moved")], &completed),
        None
    );
}
