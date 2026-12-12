use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn push_requires_loaded_commit_history_and_no_running_operation(cx: &mut TestAppContext) {
    let view = cx.new(|cx| {
        let mut config = AppConfig::default();
        config.settings.auto_scan = false;
        DepPilotView::with_config(config, PathBuf::new(), String::new(), cx)
    });
    view.update(cx, |view, _| {
        assert!(
            !view.can_push(),
            "Push must be disabled before Git status is loaded"
        );
        view.git_status = Some(GitStatus::default());
        assert!(!view.can_push(), "An unborn branch must not enable Push");
        view.git_status = Some(GitStatus {
            has_commits: true,
            ..GitStatus::default()
        });
        assert!(
            view.can_push(),
            "Existing commits must enable Push when idle"
        );
        view.operation.start(OperationKind::Git);
        assert!(
            !view.can_push(),
            "Push must be disabled while work is running"
        );
        view.operation.finish();
        assert!(
            view.can_push(),
            "Push should be enabled again after the operation"
        );
        view.git_status = None;
        assert!(
            !view.can_push(),
            "Clearing status on project switch must disable Push"
        );
    });
}

fn file(path: &str) -> ChangedFile {
    ChangedFile {
        path: path.into(),
        status: 'M',
    }
}

#[test]
fn refresh_preserves_selection_in_the_correct_staging_area() {
    let unstaged = [file("first"), file("both")];
    let staged = [file("both")];
    assert_eq!(
        refreshed_selection(Some("both".into()), true, &unstaged, &staged),
        (Some("both".into()), true)
    );
    assert_eq!(
        refreshed_selection(Some("both".into()), false, &unstaged, &staged),
        (Some("both".into()), false)
    );
}

#[test]
fn refresh_replaces_missing_selection_and_clears_clean_repository() {
    assert_eq!(
        refreshed_selection(
            Some("gone".into()),
            true,
            &[file("first")],
            &[file("staged")]
        ),
        (Some("first".into()), false)
    );
    assert_eq!(
        refreshed_selection(None, false, &[], &[file("staged")]),
        (Some("staged".into()), true)
    );
    assert_eq!(
        refreshed_selection(Some("gone".into()), true, &[], &[]),
        (None, false)
    );
}
