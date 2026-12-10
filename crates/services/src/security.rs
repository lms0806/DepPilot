mod aggregation;
mod audit;
mod dependency;
mod requests;
pub use aggregation::SecurityAggregator;
use requests::ScanRequests;

use crate::models::{DependencyRow, RequestFailure, ScanCheck, SecurityFinding};
use deppilot_core::{Dependency, Ecosystem, Vulnerability};
use deppilot_integrations::{
    audit::{self as audit_backend, AuditFinding},
    osv,
    registry::HttpRegistry,
};
use deppilot_storage::config::RegisteredProject;
use std::{
    collections::VecDeque,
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
        audit_backend::npm(path, manager).map_err(|error| error.to_string())
    }
    fn cargo_audit(&self, path: &Path) -> Result<Vec<AuditFinding>, String> {
        audit_backend::cargo(path).map_err(|error| error.to_string())
    }
}

pub struct SecurityScanResult {
    pub dependencies: Vec<DependencyRow>,
    pub findings: Vec<SecurityFinding>,
    pub failures: Vec<RequestFailure>,
    pub checks: Vec<ScanCheck>,
}
pub struct SecurityScanService;
#[derive(Clone, Copy)]
struct ScanOptions {
    latest: bool,
    security: bool,
}

impl SecurityScanService {
    pub fn latest_versions(
        rows: Vec<DependencyRow>,
        progress: impl Fn(String) + Sync,
    ) -> SecurityScanResult {
        Self::scan_impl(
            rows,
            Vec::new(),
            &LiveSecurityBackend,
            progress,
            ScanOptions {
                latest: true,
                security: false,
            },
        )
    }
    pub fn security_only(
        rows: Vec<DependencyRow>,
        projects: Vec<RegisteredProject>,
        progress: impl Fn(String) + Sync,
    ) -> SecurityScanResult {
        Self::scan_impl(
            rows,
            projects,
            &LiveSecurityBackend,
            progress,
            ScanOptions {
                latest: false,
                security: true,
            },
        )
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
        Self::scan_impl(
            rows,
            audit_projects,
            backend,
            progress,
            ScanOptions {
                latest: true,
                security: true,
            },
        )
    }
    fn scan_impl(
        rows: Vec<DependencyRow>,
        audit_projects: Vec<RegisteredProject>,
        backend: &impl SecurityBackend,
        progress: impl Fn(String) + Sync,
        options: ScanOptions,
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
                        let Some((index, row)) = next else {
                            break;
                        };
                        let checked =
                            dependency::check(row, backend, latest_requests, osv_requests, options);
                        results
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push((index, checked));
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
        results.sort_unstable_by_key(|(index, _)| *index);
        let mut aggregator = SecurityAggregator::default();
        for (_, checked) in results {
            aggregator.add_dependency(checked.row, checked.vulnerabilities, checked.checks);
        }
        if options.security {
            for project in audit_projects {
                audit::check(&project, backend, &progress, &mut aggregator);
            }
        }
        aggregator.finish()
    }
}
