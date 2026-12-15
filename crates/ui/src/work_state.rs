//! Task data and lifecycle policy, independent of GPUI widgets and executors.
use crate::operation::{OperationController, OperationKind};
use deppilot_services::{models::ProjectUpgradePlan, validation::ProjectValidationResult};

#[derive(Default)]
pub(super) struct WorkState {
    pub(super) operation: OperationController,
    pub(super) prepared_upgrade_plans: Vec<ProjectUpgradePlan>,
    pub(super) prepared_exact_version: String,
    pub(super) upgrade_errors: Vec<String>,
    pub(super) auto_check_generation: u64,
    pub(super) validation_results: Vec<ProjectValidationResult>,
}

impl WorkState {
    pub(super) fn start(&mut self, kind: OperationKind) -> bool {
        if !self.operation.start(kind) {
            return false;
        }
        // Keep errors from completed work until another operation actually starts.
        self.upgrade_errors.clear();
        true
    }
}
