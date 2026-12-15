//! UI-independent lifecycle for mutually exclusive foreground operations.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OperationKind {
    FolderDiscovery,
    DependencyScan,
    SecurityScan,
    Git,
    Validation,
    Update,
    UpdatePlanning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ValidationProgress {
    pub project_name: String,
    pub command_label: String,
}

#[derive(Default)]
enum OperationState {
    #[default]
    Idle,
    AwaitingUpdateConfirmation,
    Running {
        kind: OperationKind,
        cancel: Option<Arc<AtomicBool>>,
        progress: Option<ValidationProgress>,
    },
}

#[derive(Default)]
pub(super) struct OperationController {
    state: OperationState,
    generation: u64,
}

impl OperationController {
    pub fn is_updating(&self) -> bool {
        matches!(
            self.state,
            OperationState::Running {
                kind: OperationKind::Update,
                ..
            }
        )
    }
    pub fn is_busy(&self) -> bool {
        matches!(self.state, OperationState::Running { .. })
    }

    pub fn awaiting_confirmation(&self) -> bool {
        matches!(self.state, OperationState::AwaitingUpdateConfirmation)
    }

    pub fn request_confirmation(&mut self) {
        if !self.is_busy() {
            self.state = OperationState::AwaitingUpdateConfirmation;
        }
    }

    pub fn dismiss_confirmation(&mut self) {
        if self.awaiting_confirmation() {
            self.state = OperationState::Idle;
        }
    }

    /// Starting work invalidates any pending approval and previous progress.
    pub fn start(&mut self, kind: OperationKind) -> bool {
        if self.is_busy() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.state = OperationState::Running {
            kind,
            cancel: matches!(kind, OperationKind::Validation | OperationKind::Update)
                .then(|| Arc::new(AtomicBool::new(false))),
            progress: None,
        };
        true
    }

    pub fn id(&self) -> u64 {
        self.generation
    }

    pub fn is_current(&self, id: u64) -> bool {
        self.is_busy() && self.generation == id
    }

    pub fn cancel_token(&self) -> Option<Arc<AtomicBool>> {
        match &self.state {
            OperationState::Running { cancel, .. } => cancel.clone(),
            _ => None,
        }
    }

    pub fn can_cancel(&self) -> bool {
        matches!(
            &self.state,
            OperationState::Running {
                cancel: Some(_),
                ..
            }
        )
    }

    /// Keep the operation active until its worker completes cancellation/rollback.
    pub fn request_cancel(&self) -> bool {
        if let Some(cancel) = self.cancel_token() {
            cancel.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    pub fn set_progress(&mut self, id: u64, value: ValidationProgress) {
        if !self.is_current(id) {
            return;
        }
        if let OperationState::Running {
            kind: OperationKind::Validation | OperationKind::Update,
            progress,
            ..
        } = &mut self.state
        {
            *progress = Some(value);
        }
    }

    pub fn progress(&self) -> Option<&ValidationProgress> {
        match &self.state {
            OperationState::Running { progress, .. } => progress.as_ref(),
            _ => None,
        }
    }

    /// Success, failure and cancellation share the same cleanup boundary.
    pub fn finish(&mut self) {
        self.state = OperationState::Idle;
    }
}

impl Drop for OperationController {
    fn drop(&mut self) {
        self.request_cancel();
    }
}

#[cfg(test)]
#[path = "../tests/unit/operation_test.rs"]
mod tests;
