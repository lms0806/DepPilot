use super::{SecurityAggregator, SecurityBackend};
use crate::models::{ScanCheck, ScanStatus};
use deppilot_core::detect_package_manager;
use deppilot_storage::config::RegisteredProject;

pub(super) fn check(
    project: &RegisteredProject,
    backend: &impl SecurityBackend,
    progress: &impl Fn(String),
    aggregator: &mut SecurityAggregator,
) {
    match detect_package_manager(&project.path) {
        Ok(Some(manager)) => {
            let request = match manager.as_str() {
                "yarn" => "yarn audit",
                "bun" => "bun audit",
                "pnpm" => "pnpm audit",
                _ => "npm audit",
            };
            progress(format!("{request} 실행 중: {}", project.name));
            aggregator.add_audit(
                project,
                request,
                backend.npm_audit(&project.path, manager.as_str()),
            );
        }
        Err(error) => aggregator.record_check(ScanCheck {
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            dependency: None,
            request: "Node audit 준비",
            status: ScanStatus::Failed(error.to_string()),
        }),
        Ok(None) => {
            if project.path.join("package.json").exists() {
                aggregator.record_check(ScanCheck {
                    project_id: project.id.clone(),
                    project_name: project.name.clone(),
                    dependency: None,
                    request: "Node audit 준비",
                    status: ScanStatus::Skipped {
                        reason: "패키지 관리자를 확인할 수 없어 audit를 생략했습니다".into(),
                    },
                });
            }
        }
    }
    if project.path.join("Cargo.lock").exists() {
        progress(format!("cargo audit 실행 중: {}", project.name));
        aggregator.add_audit(project, "cargo audit", backend.cargo_audit(&project.path));
    }
}
