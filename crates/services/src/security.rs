use crate::models::{DependencyRow, RequestFailure, SecurityFinding};
use deppilot_core::{Dependency, Ecosystem, Severity, Vulnerability};
use deppilot_integrations::{
    audit::{self, AuditFinding},
    osv,
    registry::HttpRegistry,
};
use deppilot_storage::config::RegisteredProject;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::Hash,
    mem::take,
    path::Path,
    sync::{Arc, Mutex, OnceLock, PoisonError},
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

type SharedResponse<T> = Arc<OnceLock<Result<T, String>>>;

/// One response per key within a scan, including concurrent requests and failures.
/// The map lock is released before network work so unrelated keys run in parallel.
struct ScanRequests<K, V> {
    responses: Mutex<HashMap<K, SharedResponse<V>>>,
}

impl<K: Eq + Hash, V: Clone> ScanRequests<K, V> {
    fn new() -> Self {
        Self {
            responses: Mutex::new(HashMap::new()),
        }
    }

    fn get_or_request(
        &self,
        key: K,
        request: impl FnOnce() -> Result<V, String>,
    ) -> Result<V, String> {
        let response = {
            let mut responses = self
                .responses
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            Arc::clone(responses.entry(key).or_default())
        };
        response.get_or_init(request).clone()
    }
}

pub struct SecurityScanResult {
    pub dependencies: Vec<DependencyRow>,
    pub findings: Vec<SecurityFinding>,
    pub failures: Vec<RequestFailure>,
}
pub struct SecurityScanService;
struct LatestOnlyBackend;
impl SecurityBackend for LatestOnlyBackend {
    fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, String> {
        LiveSecurityBackend.latest(ecosystem, package)
    }
    fn query(&self, _: &Dependency) -> Result<Vec<Vulnerability>, String> {
        Ok(Vec::new())
    }
    fn npm_audit(&self, _: &Path, _: &str) -> Result<Vec<AuditFinding>, String> {
        Ok(Vec::new())
    }
    fn cargo_audit(&self, _: &Path) -> Result<Vec<AuditFinding>, String> {
        Ok(Vec::new())
    }
}
impl SecurityScanService {
    pub fn latest_versions(
        rows: Vec<DependencyRow>,
        progress: impl Fn(String) + Sync,
    ) -> SecurityScanResult {
        Self::scan_with_progress(rows, Vec::new(), &LatestOnlyBackend, progress)
    }
    pub fn security_only(
        rows: Vec<DependencyRow>,
        projects: Vec<RegisteredProject>,
        progress: impl Fn(String) + Sync,
    ) -> SecurityScanResult {
        Self::scan_impl(rows, projects, &LiveSecurityBackend, progress, false)
    }
    pub fn scan(rows: Vec<DependencyRow>, projects: Vec<RegisteredProject>) -> SecurityScanResult {
        Self::scan_with(rows, projects, &LiveSecurityBackend)
    }
    pub fn scan_with(
        rows: Vec<DependencyRow>,
        audit_projects: Vec<RegisteredProject>,
        backend: &impl SecurityBackend,
    ) -> SecurityScanResult {
        Self::scan_with_progress(rows, audit_projects, backend, |_| {})
    }
    pub fn scan_with_progress(
        rows: Vec<DependencyRow>,
        audit_projects: Vec<RegisteredProject>,
        backend: &impl SecurityBackend,
        progress: impl Fn(String) + Sync,
    ) -> SecurityScanResult {
        Self::scan_impl(rows, audit_projects, backend, progress, true)
    }
    fn scan_impl(
        rows: Vec<DependencyRow>,
        audit_projects: Vec<RegisteredProject>,
        backend: &impl SecurityBackend,
        progress: impl Fn(String) + Sync,
        check_latest: bool,
    ) -> SecurityScanResult {
        let total = rows.len();
        let completed = Mutex::new(0_usize);
        progress(format!("버전·OSV 검사 진행 중: 0/{total}"));
        let latest_requests = ScanRequests::new();
        let osv_requests = ScanRequests::new();
        let worker_count = rows.len().min(8);
        let queue = Arc::new(Mutex::new(
            rows.into_iter().enumerate().collect::<VecDeque<_>>(),
        ));
        let results = Arc::new(Mutex::new(Vec::new()));
        thread::scope(|scope| {
            for _ in 0..worker_count {
                let queue = Arc::clone(&queue);
                let results = Arc::clone(&results);
                let latest_requests = &latest_requests;
                let osv_requests = &osv_requests;
                let progress = &progress;
                let completed = &completed;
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
                        let package_key = (row.dependency.ecosystem, row.dependency.name.clone());
                        if check_latest {
                            match latest_requests.get_or_request(package_key.clone(), || {
                                backend.latest(row.dependency.ecosystem, &row.dependency.name)
                            }) {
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
                        }
                        let osv_key = (package_key, row.dependency.current_version.clone());
                        let vulnerabilities = match osv_requests
                            .get_or_request(osv_key, || backend.query(&row.dependency))
                        {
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
                        let mut count = completed.lock().unwrap_or_else(PoisonError::into_inner);
                        *count = count.saturating_add(1);
                        progress(format!("버전·OSV 검사 진행 중: {count}/{total}"));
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
                        current_version: row.dependency.current_version.clone(),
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
            let npm_manager = deppilot_core::detect_package_manager(&project.path)
                .ok()
                .flatten()
                .map(|manager| manager.as_str())
                .filter(|manager| matches!(*manager, "npm" | "pnpm" | "yarn" | "bun"));
            if let Some(manager) = npm_manager {
                progress(format!("{manager} audit 실행 중: {}", project.name));
                match backend.npm_audit(&project.path, manager) {
                    Ok(audit_findings) => {
                        found.extend(audit_findings.into_iter().map(|finding| SecurityFinding {
                            current_version: finding.current_version,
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
                        request: match manager {
                            "yarn" => "yarn audit",
                            "bun" => "bun audit",
                            "pnpm" => "pnpm audit",
                            _ => "npm audit",
                        },
                        message: error,
                    }),
                }
            }
            if project.path.join("Cargo.lock").exists() {
                progress(format!("cargo audit 실행 중: {}", project.name));
                match backend.cargo_audit(&project.path) {
                    Ok(audit_findings) => {
                        found.extend(audit_findings.into_iter().map(|finding| SecurityFinding {
                            current_version: finding.current_version,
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
