use super::*;

fn progress() -> ValidationProgress {
    ValidationProgress {
        project_name: "demo".into(),
        command_label: "test".into(),
    }
}

#[test]
fn every_operation_excludes_other_work_and_clears_approval() {
    for kind in [
        OperationKind::FolderDiscovery,
        OperationKind::DependencyScan,
        OperationKind::SecurityScan,
        OperationKind::Git,
        OperationKind::Validation,
        OperationKind::Update,
        OperationKind::UpdatePlanning,
    ] {
        let mut controller = OperationController::default();
        controller.request_confirmation();
        assert!(controller.awaiting_confirmation());
        assert!(!controller.is_busy());
        assert!(controller.start(kind));
        let id = controller.id();
        assert!(!controller.awaiting_confirmation());
        assert!(!controller.start(OperationKind::Git));
        controller.request_confirmation();
        controller.dismiss_confirmation();
        assert!(controller.is_current(id));
        controller.finish();
        assert!(!controller.is_busy());
        assert!(controller.start(OperationKind::Git));
    }
}

#[test]
fn cancel_keeps_work_locked_until_worker_finishes_and_next_token_is_fresh() {
    for kind in [OperationKind::Validation, OperationKind::Update] {
        let mut controller = OperationController::default();
        assert!(controller.start(kind));
        let token = controller.cancel_token().unwrap();
        controller.set_progress(controller.id(), progress());
        assert!(controller.request_cancel());
        assert!(token.load(Ordering::Relaxed));
        assert!(controller.is_busy());
        assert!(!controller.start(OperationKind::Git));
        controller.finish();
        assert!(!controller.can_cancel());
        assert!(controller.progress().is_none());
        assert!(controller.start(kind));
        assert!(!controller.cancel_token().unwrap().load(Ordering::Relaxed));
    }
}

#[test]
fn completed_or_previous_operation_cannot_publish_progress() {
    let mut controller = OperationController::default();
    assert!(controller.start(OperationKind::Validation));
    let old_id = controller.id();
    controller.finish();
    controller.set_progress(old_id, progress());
    assert!(controller.progress().is_none());
    assert!(controller.start(OperationKind::Update));
    controller.set_progress(old_id, progress());
    assert!(controller.progress().is_none());
    controller.set_progress(controller.id(), progress());
    assert_eq!(controller.progress(), Some(&progress()));
}

#[test]
fn non_validation_work_has_no_cancel_or_validation_progress() {
    let mut controller = OperationController::default();
    assert!(!controller.request_cancel());
    assert!(controller.start(OperationKind::SecurityScan));
    assert!(!controller.can_cancel());
    assert!(!controller.request_cancel());
    controller.set_progress(controller.id(), progress());
    assert!(controller.progress().is_none());
}

#[test]
fn dismissing_approval_returns_to_idle() {
    let mut controller = OperationController::default();
    controller.request_confirmation();
    controller.dismiss_confirmation();
    assert!(!controller.awaiting_confirmation());
    assert!(!controller.is_busy());
}

#[test]
fn dropping_controller_requests_worker_cancellation() {
    let mut controller = OperationController::default();
    assert!(controller.start(OperationKind::Validation));
    let token = controller.cancel_token().unwrap();
    drop(controller);
    assert!(token.load(Ordering::Relaxed));
}

#[test]
fn closing_update_requests_cancel_but_waits_until_worker_finishes() {
    let mut controller = OperationController::default();
    assert!(!controller.is_updating());
    assert!(controller.start(OperationKind::Update));
    assert!(controller.is_updating());
    let cancel = controller.cancel_token().unwrap();
    assert!(controller.request_cancel());
    assert!(cancel.load(Ordering::Relaxed));
    assert!(controller.is_busy());
    assert!(controller.is_updating());
    controller.finish();
    assert!(!controller.is_updating());
    assert!(!controller.is_busy());
}
