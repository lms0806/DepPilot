use crate::models::{DependencyRow, RequestFailure, SecurityFinding};
use deppilot_core::{Dependency, Ecosystem, Severity, Vulnerability};
use deppilot_integrations::{
    audit::{self, AuditFinding},
    osv,
    registry::HttpRegistry,
};
use deppilot_storage::config::RegisteredProject;
use std::{
    collections::{HashSet, VecDeque},
    mem::take,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    thread,
};
use url::Url;

/// Return the parsed HTTPS address that may be passed to an external browser.
pub fn https_advisory_url(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return None;
    }
    Some(url.into())
}

pub trait SecurityBackend: Sync {
    fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, String>;
    fn query(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String>;
    fn npm_audit(&self, path: &Path, manager: &str) -> Result<Vec<AuditFinding>, String>;
    fn cargo_audit(&self, path: &Path) -> Result<Vec<AuditFinding>, String>;
}

pub struct LiveSecurityBackend;
impl SecurityBackend for LiveSecurityBackend {
    fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, String> {
        HttpRegistry::latest_blocking(ecosystem, package).map_err(|error| error.to_string())
    }
    fn query(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String> {
        osv::query_blocking(dependency).map_err(|error| error.to_string())
    }
    fn npm_audit(&self, path: &Path, manager: &str) -> Result<Vec<AuditFinding>, String> {
        audit::npm(path, manager).map_err(|error| error.to_string())
    }
    fn cargo_audit(&self, path: &Path) -> Result<Vec<AuditFinding>, String> {
        audit::cargo(path).map_err(|error| error.to_string())
    }
}

pub struct SecurityScanResult {
    pub dependencies: Vec<DependencyRow>,
    pub findings: Vec<SecurityFinding>,
    pub failures: Vec<RequestFailure>,
}
pub struct SecurityScanService;
impl SecurityScanService {
    pub fn scan(rows: Vec<DependencyRow>, projects: Vec<RegisteredProject>) -> SecurityScanResult {
        Self::scan_with(rows, projects, &LiveSecurityBackend)
    }
    pub fn scan_with(
        rows: Vec<DependencyRow>,
        audit_projects: Vec<RegisteredProject>,
        backend: &impl SecurityBackend,
    ) -> SecurityScanResult {
        let worker_count = rows.len().min(8);
        let queue = Arc::new(Mutex::new(
            rows.into_iter().enumerate().collect::<VecDeque<_>>(),
        ));
        let results = Arc::new(Mutex::new(Vec::new()));
        thread::scope(|scope| {
            for _ in 0..worker_count {
                let queue = Arc::clone(&queue);
                let results = Arc::clone(&results);
                scope.spawn(move || {
                    loop {
                        let next = queue
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .pop_front();
                        let Some((index, mut row)) = next else {
                            break;
                        };
                        let mut failures = Vec::new();
                        match backend.latest(row.dependency.ecosystem, &row.dependency.name) {
                            Ok(version) => row.latest = Some(version),
                            Err(error) => failures.push(RequestFailure {
                                project_id: row.project_id.clone(),
                                project_name: row.project_name.clone(),
                                crate_name: row.crate_name.clone(),
                                dependency_name: row.dependency.name.clone(),
                                request: "최신 버전 조회",
                                message: error,
                            }),
                        }
                        let vulnerabilities = match backend.query(&row.dependency) {
                            Ok(vulnerabilities) => vulnerabilities,
                            Err(error) => {
                                failures.push(RequestFailure {
                                    project_id: row.project_id.clone(),
                                    project_name: row.project_name.clone(),
                                    crate_name: row.crate_name.clone(),
                                    dependency_name: row.dependency.name.clone(),
                                    request: "OSV 취약점 조회",
                                    message: error,
                                });
                                Vec::new()
                            }
                        };
                        results
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((index, row, vulnerabilities, failures));
                    }
                });
            }
        });
        let mut results = {
            let mut results = results.lock().unwrap_or_else(PoisonError::into_inner);
            take(&mut *results)
        };
        results.sort_unstable_by_key(|(index, _, _, _)| *index);
        let mut rows = Vec::with_capacity(results.len());
        let mut found = Vec::new();
        let mut failures = Vec::new();
        for (_, row, vulnerabilities, mut request_failures) in results {
            found.extend(
                vulnerabilities
                    .into_iter()
                    .map(|vulnerability| SecurityFinding {
                        project_id: row.project_id.clone(),
                        project_name: row.project_name.clone(),
                        crate_name: row.crate_name.clone(),
                        dependency_name: row.dependency.name.clone(),
                        vulnerability,
                    }),
            );
            rows.push(row);
            failures.append(&mut request_failures);
        }
        for project in audit_projects {
            let npm_manager = if project.path.join("pnpm-lock.yaml").exists() {
                Some("pnpm")
            } else if project.path.join("package-lock.json").exists() {
                Some("npm")
            } else {
                None
            };
            if let Some(manager) = npm_manager {
                match backend.npm_audit(&project.path, manager) {
                    Ok(audit_findings) => {
                        found.extend(audit_findings.into_iter().map(|finding| SecurityFinding {
                            project_id: project.id.clone(),
                            project_name: project.name.clone(),
                            crate_name: None,
                            dependency_name: finding.package_name,
                            vulnerability: finding.vulnerability,
                        }));
                    }
                    Err(error) => failures.push(RequestFailure {
                        project_id: project.id.clone(),
                        project_name: project.name.clone(),
                        crate_name: None,
                        dependency_name: "프로젝트 전체".into(),
                        request: "npm audit",
                        message: error,
                    }),
                }
            }
            if project.path.join("Cargo.lock").exists() {
                match backend.cargo_audit(&project.path) {
                    Ok(audit_findings) => {
                        found.extend(audit_findings.into_iter().map(|finding| SecurityFinding {
                            project_id: project.id.clone(),
                            project_name: project.name.clone(),
                            crate_name: None,
                            dependency_name: finding.package_name,
                            vulnerability: finding.vulnerability,
                        }));
                    }
                    Err(error) => failures.push(RequestFailure {
                        project_id: project.id.clone(),
                        project_name: project.name.clone(),
                        crate_name: None,
                        dependency_name: "프로젝트 전체".into(),
                        request: "cargo audit",
                        message: error,
                    }),
                }
            }
        }
        let mut seen = HashSet::new();
        found.retain(|finding| {
            seen.insert((
                finding.project_id.clone(),
                finding.dependency_name.clone(),
                finding.vulnerability.id.clone(),
            ))
        });
        found.sort_by(|left, right| {
            severity_rank(right.vulnerability.severity)
                .cmp(&severity_rank(left.vulnerability.severity))
        });
        SecurityScanResult {
            dependencies: rows,
            findings: found,
            failures,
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
