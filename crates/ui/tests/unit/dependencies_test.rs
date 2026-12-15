use super::*;
use deppilot_core::{Dependency, DependencyKind};
use gpui::TestAppContext;

#[gpui::test]
fn new_work_clears_previous_update_errors_but_rejected_work_keeps_them(cx: &mut TestAppContext) {
    let view = cx.new(|cx| {
        let mut config = AppConfig::default();
        config.settings.auto_scan = false;
        DepPilotView::with_config(config, PathBuf::new(), String::new(), cx)
    });
    view.update(cx, |view, _| {
        for kind in [
            OperationKind::FolderDiscovery,
            OperationKind::DependencyScan,
            OperationKind::SecurityScan,
            OperationKind::Git,
            OperationKind::Validation,
            OperationKind::Update,
            OperationKind::UpdatePlanning,
        ] {
            view.work.upgrade_errors = vec!["Previous update failed".into()];
            assert!(view.start_operation(kind), "New operation must start");
            assert!(
                view.work.upgrade_errors.is_empty(),
                "Old update errors must be cleared for {kind:?}"
            );
            view.work.upgrade_errors = vec!["Current failure message".into()];
            assert!(
                !view.start_operation(OperationKind::Git),
                "Concurrent work must be rejected"
            );
            assert_eq!(
                view.work.upgrade_errors,
                vec!["Current failure message"],
                "Rejected work must not dismiss current errors"
            );
            view.work.operation.finish();
            assert_eq!(
                view.work.upgrade_errors,
                vec!["Current failure message"],
                "Completion must keep its errors visible until dismissed or new work begins"
            );
        }
    });
}

#[test]
fn selection_identity_uses_project_id_and_dependency_kind() {
    let row = DependencyRow {
        project_id: "project-one".into(),
        project_index: 0,
        project_name: "same-name".into(),
        crate_name: None,
        manifest_path: None,
        cargo_workspace: false,
        latest: None,
        dependency: Dependency {
            name: "demo".into(),
            ecosystem: Ecosystem::Npm,
            requirement: "^1.0.0".into(),
            current_version: None,
            kind: DependencyKind::Direct,
        },
    };
    let key = dependency_selection_key(&row);
    let mut other = row.clone();
    other.project_index = 5;
    other.project_name = "renamed".into();
    assert_eq!(key, dependency_selection_key(&other));
    other.project_id = "project-two".into();
    assert_ne!(key, dependency_selection_key(&other));
    other = row;
    other.dependency.kind = DependencyKind::Development;
    assert_ne!(key, dependency_selection_key(&other));
    other.dependency.kind = DependencyKind::Direct;
    other.manifest_path = Some("member/Cargo.toml".into());
    assert_ne!(key, dependency_selection_key(&other));
    other.manifest_path = None;
    other.cargo_workspace = true;
    assert_ne!(key, dependency_selection_key(&other));
}
