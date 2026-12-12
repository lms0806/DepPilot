use super::SecurityScanResult;
use crate::models::{DependencyRow, RequestFailure, ScanCheck, ScanStatus, SecurityFinding};
use deppilot_core::redaction::redact;
use deppilot_core::{Severity, Vulnerability};
use deppilot_integrations::audit::AuditFinding;
use deppilot_storage::config::RegisteredProject;
use std::collections::HashSet;

/// Normalizes backend results and owns finding deduplication/presentation order.
#[derive(Default)]
pub struct SecurityAggregator {
    dependencies: Vec<DependencyRow>,
    findings: Vec<SecurityFinding>,
    checks: Vec<ScanCheck>,
    failures: Vec<RequestFailure>,
}

impl SecurityAggregator {
    pub fn add_dependency(
        &mut self,
        row: DependencyRow,
        vulnerabilities: Vec<Vulnerability>,
        checks: Vec<ScanCheck>,
    ) {
        self.findings.extend(
            vulnerabilities
                .into_iter()
                .map(|vulnerability| SecurityFinding {
                    current_version: row.dependency.current_version.clone(),
                    project_id: row.project_id.clone(),
                    project_name: row.project_name.clone(),
                    crate_name: row.crate_name.clone(),
                    dependency_name: row.dependency.name.clone(),
                    vulnerability,
                }),
        );
        for check in checks {
            self.record_check(check);
        }
        self.dependencies.push(row);
    }

    pub fn add_audit(
        &mut self,
        project: &RegisteredProject,
        request: &'static str,
        result: Result<Vec<AuditFinding>, String>,
    ) {
        let status = match result {
            Ok(findings) => {
                self.findings
                    .extend(findings.into_iter().map(|finding| SecurityFinding {
                        current_version: finding.current_version,
                        project_id: project.id.clone(),
                        project_name: project.name.clone(),
                        crate_name: None,
                        dependency_name: finding.package_name,
                        vulnerability: finding.vulnerability,
                    }));
                ScanStatus::Completed
            }
            Err(error) => ScanStatus::Failed(error),
        };
        self.record_check(ScanCheck {
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            dependency: None,
            request,
            status,
        });
    }

    pub(super) fn record_check(&mut self, mut check: ScanCheck) {
        if let ScanStatus::Failed(message) | ScanStatus::Skipped { reason: message } =
            &mut check.status
        {
            *message = redact(message);
        }
        if let ScanStatus::Failed(message) = &check.status {
            self.failures.push(RequestFailure {
                project_id: check.project_id.clone(),
                project_name: check.project_name.clone(),
                crate_name: check
                    .dependency
                    .as_ref()
                    .and_then(|identity| identity.crate_name.clone()),
                dependency_name: check
                    .dependency
                    .as_ref()
                    .map_or_else(|| "프로젝트 전체".into(), |identity| identity.name.clone()),
                request: check.request,
                message: message.clone(),
            });
        }
        self.checks.push(check);
    }

    pub fn finish(self) -> SecurityScanResult {
        let mut found = self.findings;
        let mut seen = HashSet::new();
        let versioned = found
            .iter()
            .filter(|finding| finding.current_version.is_some())
            .map(|finding| {
                (
                    finding.project_id.clone(),
                    finding.dependency_name.clone(),
                    finding.vulnerability.id.clone(),
                )
            })
            .collect::<HashSet<_>>();
        found.retain(|finding| {
            if finding.current_version.is_none()
                && versioned.contains(&(
                    finding.project_id.clone(),
                    finding.dependency_name.clone(),
                    finding.vulnerability.id.clone(),
                ))
            {
                return false;
            }
            seen.insert((
                finding.project_id.clone(),
                finding.dependency_name.clone(),
                finding.vulnerability.id.clone(),
                finding.current_version.clone(),
            ))
        });
        found.sort_by(|left, right| {
            severity_rank(right.vulnerability.severity)
                .cmp(&severity_rank(left.vulnerability.severity))
        });
        SecurityScanResult {
            dependencies: self.dependencies,
            findings: found,
            failures: self.failures,
            checks: self.checks,
        }
    }
}
fn severity_rank(severity: Severity) -> u8 {
    match severity {
        Severity::Critical => 4,
        Severity::High => 3,
        Severity::Medium => 2,
        Severity::Low => 1,
        Severity::Unknown => 0,
    }
}
