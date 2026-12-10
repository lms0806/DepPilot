use super::{ScanOptions, ScanRequests, SecurityBackend};
use crate::models::{DependencyRow, ScanCheck, ScanStatus};
use deppilot_core::{Ecosystem, Vulnerability};

type PackageKey = (Ecosystem, String);
type VersionKey = (PackageKey, Option<String>);

pub(super) struct CheckedDependency {
    pub row: DependencyRow,
    pub vulnerabilities: Vec<Vulnerability>,
    pub checks: Vec<ScanCheck>,
}

fn check_status(row: &DependencyRow, request: &'static str, status: ScanStatus) -> ScanCheck {
    ScanCheck {
        project_id: row.project_id.clone(),
        project_name: row.project_name.clone(),
        dependency: Some(row.identity()),
        request,
        status,
    }
}

pub(super) fn check(
    mut row: DependencyRow,
    backend: &impl SecurityBackend,
    latest_requests: &ScanRequests<PackageKey, String>,
    osv_requests: &ScanRequests<VersionKey, Vec<Vulnerability>>,
    options: ScanOptions,
) -> CheckedDependency {
    let mut checks = Vec::new();
    let package_key = (row.dependency.ecosystem, row.dependency.name.clone());
    if options.latest {
        let status = match latest_requests.get_or_request(package_key.clone(), || {
            backend.latest(row.dependency.ecosystem, &row.dependency.name)
        }) {
            Ok(version) => {
                row.latest = Some(version);
                ScanStatus::Completed
            }
            Err(error) => ScanStatus::Failed(error),
        };
        checks.push(check_status(&row, "최신 버전 조회", status));
    }
    let mut vulnerabilities = Vec::new();
    if options.security {
        let status = if row.dependency.current_version.is_none() {
            ScanStatus::Skipped {
                reason: "설치 버전을 확인할 수 없어 OSV 검사를 생략했습니다".into(),
            }
        } else {
            let osv_key = (package_key, row.dependency.current_version.clone());
            match osv_requests.get_or_request(osv_key, || backend.query(&row.dependency)) {
                Ok(found) => {
                    vulnerabilities = found;
                    ScanStatus::Completed
                }
                Err(error) => ScanStatus::Failed(error),
            }
        };
        checks.push(check_status(&row, "OSV 취약점 조회", status));
    }
    CheckedDependency {
        row,
        vulnerabilities,
        checks,
    }
}
