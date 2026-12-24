use deppilot_core::{Dependency, DependencyKind, Ecosystem, Severity, Vulnerability};
use deppilot_integrations::audit::AuditFinding;
use deppilot_services::{
    models::{DependencyRow, ScanStatus},
    security::{SecurityAggregator, SecurityBackend, SecurityScanService},
};
use deppilot_storage::config::RegisteredProject;
use std::{fs, path::Path, sync::Mutex};

fn vulnerability(id: &str, severity: Severity) -> Vulnerability {
    Vulnerability {
        id: id.into(),
        severity,
        aliases: Vec::new(),
        summary: None,
        advisory_url: None,
        fixed_versions: Vec::new(),
        details: None,
        affected_versions: Vec::new(),
    }
}

fn row(name: &str) -> DependencyRow {
    DependencyRow {
        project_id: "project-demo".into(),
        project_index: 0,
        project_name: "demo".into(),
        crate_name: None,
        manifest_path: None,
        cargo_workspace: false,
        latest: None,
        dependency: Dependency {
            name: name.into(),
            ecosystem: Ecosystem::Npm,
            requirement: "^1.0.0".into(),
            current_version: Some("1.0.0".into()),
            kind: DependencyKind::Direct,
        },
    }
}

type OsvRequestKey = (Ecosystem, String, Option<String>);

#[derive(Default)]
struct FakeSecurity {
    audit_error: bool,
    managers: Mutex<Vec<String>>,
    latest_requests: Mutex<Vec<(Ecosystem, String)>>,
    osv_requests: Mutex<Vec<OsvRequestKey>>,
}

impl SecurityBackend for FakeSecurity {
    fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, String> {
        self.latest_requests
            .lock()
            .expect("latest request log lock")
            .push((ecosystem, package.into()));
        if package == "registry-bad" {
            Err("registry unavailable".into())
        } else {
            Ok("2.0.0".into())
        }
    }
    fn query(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String> {
        self.osv_requests
            .lock()
            .expect("OSV request log lock")
            .push((
                dependency.ecosystem,
                dependency.name.clone(),
                dependency.current_version.clone(),
            ));
        match dependency.name.as_str() {
            "osv-bad" => Err("OSV unavailable".into()),
            "registry-bad" => Ok(vec![vulnerability("low", Severity::Low)]),
            _ => Ok(vec![vulnerability("shared", Severity::High)]),
        }
    }
    fn npm_audit(&self, _: &Path, manager: &str) -> Result<Vec<AuditFinding>, String> {
        self.managers
            .lock()
            .expect("audit manager log lock")
            .push(manager.into());
        if self.audit_error {
            return Err("npm audit failed".into());
        }
        Ok(vec![AuditFinding {
            current_version: None,
            package_name: "ok".into(),
            vulnerability: vulnerability("shared", Severity::High),
        }])
    }
    fn cargo_audit(&self, _: &Path) -> Result<Vec<AuditFinding>, String> {
        if self.audit_error {
            return Err("cargo audit failed".into());
        }
        Ok(vec![AuditFinding {
            current_version: None,
            package_name: "transitive".into(),
            vulnerability: vulnerability("critical", Severity::Critical),
        }])
    }
}

fn project(path: &Path) -> RegisteredProject {
    RegisteredProject {
        ssh: None,
        id: "project-demo".into(),
        name: "demo".into(),
        path: path.to_owned(),
        enabled: true,
        detected_from: None,
    }
}

#[test]
fn pnpm_workspace_member_audit_runs_instead_of_being_skipped() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let member = root.join("apps/web");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"packageManager":"pnpm@12.29.0"}"#,
    )
    .unwrap();
    fs::write(root.join("pnpm-workspace.yaml"), "packages: ['apps/*']\n").unwrap();
    fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
    fs::write(member.join("package.json"), "{}").unwrap();
    let backend = FakeSecurity::default();
    let result = SecurityScanService::scan_with(Vec::new(), vec![project(&member)], &backend);
    assert_eq!(*backend.managers.lock().unwrap(), vec!["pnpm"]);
    assert!(
        result
            .checks
            .iter()
            .any(|check| check.request == "pnpm audit"
                && matches!(check.status, ScanStatus::Completed)),
        "Workspace member audit must run successfully"
    );
    assert!(
        !result
            .checks
            .iter()
            .any(|check| matches!(check.status, ScanStatus::Skipped { .. })),
        "Workspace detection must not produce a skipped audit"
    );
}

#[test]
fn security_result_failures_and_check_statuses_do_not_store_credentials() {
    let mut aggregator = SecurityAggregator::default();
    aggregator.add_audit(
        &project(Path::new(".")),
        "npm audit",
        Err("failed https://user:private-password@registry.example/?token=private-token".into()),
    );
    let result = aggregator.finish();
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.checks.len(), 1);
    let message = &result.failures[0].message;
    assert!(!message.contains("private-password"));
    assert!(!message.contains("private-token"));
    assert!(message.contains("registry.example"));
    assert!(matches!(&result.checks[0].status, ScanStatus::Failed(value) if value == message));
}

#[test]
fn partial_network_failures_keep_successes_row_order_and_deduplicated_sorted_findings() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
    fs::write(dir.path().join("Cargo.lock"), "").unwrap();
    let backend = FakeSecurity::default();
    let result = SecurityScanService::scan_with(
        vec![row("osv-bad"), row("registry-bad"), row("ok")],
        vec![project(dir.path())],
        &backend,
    );
    let names = result
        .dependencies
        .iter()
        .map(|row| row.dependency.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["osv-bad", "registry-bad", "ok"]);
    assert_eq!(result.dependencies[0].latest.as_deref(), Some("2.0.0"));
    assert!(result.dependencies[1].latest.is_none());
    assert_eq!(result.findings.len(), 3);
    assert_eq!(
        result
            .findings
            .iter()
            .map(|finding| finding.vulnerability.severity)
            .collect::<Vec<_>>(),
        [Severity::Critical, Severity::High, Severity::Low]
    );
    assert_eq!(result.failures.len(), 2);
    assert!(result.failures.iter().any(
        |failure| failure.dependency_name == "osv-bad" && failure.request == "OSV 취약점 조회"
    ));
    assert!(
        result
            .failures
            .iter()
            .any(|failure| failure.dependency_name == "registry-bad"
                && failure.request == "최신 버전 조회")
    );
    assert_eq!(*backend.managers.lock().unwrap(), ["pnpm"]);
}

#[test]
fn audit_errors_are_not_silently_treated_as_clean_security_results() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package-lock.json"), "").unwrap();
    fs::write(dir.path().join("Cargo.lock"), "").unwrap();
    let backend = FakeSecurity {
        audit_error: true,
        ..FakeSecurity::default()
    };
    let result = SecurityScanService::scan_with(Vec::new(), vec![project(dir.path())], &backend);
    assert_eq!(result.failures.len(), 2);
    assert!(result.findings.is_empty());
    assert_eq!(*backend.managers.lock().unwrap(), ["npm"]);
}

#[test]
fn identical_advisories_in_same_named_projects_are_preserved() {
    let first = row("ok");
    let mut second = first.clone();
    second.project_index = 1;
    second.project_id = "project-other".into();
    let result =
        SecurityScanService::scan_with(vec![first, second], Vec::new(), &FakeSecurity::default());
    assert_eq!(result.findings.len(), 2);
    assert!(
        result
            .findings
            .iter()
            .all(|finding| finding.project_name == "demo")
    );
    assert_ne!(result.findings[0].project_id, result.findings[1].project_id);
    assert!(result.failures.is_empty());
}

#[test]
fn concurrent_duplicate_requests_are_shared_but_results_keep_each_project() {
    let rows = (0..24)
        .map(|index| {
            let mut row = row("ok");
            row.project_index = index;
            row.project_id = format!("project-{index}");
            row.crate_name = Some(format!("crate-{index}"));
            row.dependency.kind = if index % 2 == 0 {
                DependencyKind::Direct
            } else {
                DependencyKind::Development
            };
            row
        })
        .collect();
    let backend = FakeSecurity::default();
    let result = SecurityScanService::scan_with(rows, Vec::new(), &backend);
    assert_eq!(backend.latest_requests.lock().unwrap().len(), 1);
    assert_eq!(backend.osv_requests.lock().unwrap().len(), 1);
    assert_eq!(result.dependencies.len(), 24);
    assert_eq!(result.findings.len(), 24);
    for (index, row) in result.dependencies.iter().enumerate() {
        assert_eq!(row.project_index, index);
        assert_eq!(row.latest.as_deref(), Some("2.0.0"));
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.project_id == row.project_id
                    && finding.crate_name == row.crate_name)
        );
    }
    assert!(result.failures.is_empty());
}

#[test]
fn request_keys_separate_ecosystems_packages_and_installed_versions() {
    let first = row("ok");
    let mut other_version = first.clone();
    other_version.dependency.current_version = Some("1.1.0".into());
    let mut other_ecosystem = first.clone();
    other_ecosystem.dependency.ecosystem = Ecosystem::Cargo;
    let mut unknown_version = first.clone();
    unknown_version.dependency.current_version = None;
    let rows = vec![
        first,
        other_version,
        other_ecosystem,
        unknown_version,
        row("other-package"),
    ];
    let backend = FakeSecurity::default();
    SecurityScanService::scan_with(rows.clone(), Vec::new(), &backend);
    assert_eq!(backend.latest_requests.lock().unwrap().len(), 3);
    assert_eq!(backend.osv_requests.lock().unwrap().len(), 4);
    for row in rows {
        let dependency = row.dependency;
        assert!(
            backend
                .latest_requests
                .lock()
                .unwrap()
                .contains(&(dependency.ecosystem, dependency.name.clone()))
        );
        if dependency.current_version.is_some() {
            assert!(backend.osv_requests.lock().unwrap().contains(&(
                dependency.ecosystem,
                dependency.name,
                dependency.current_version
            )));
        }
    }
}

#[test]
fn shared_failures_are_reported_for_each_project_and_retried_on_next_scan() {
    let backend = FakeSecurity::default();
    let mut other_registry = row("registry-bad");
    other_registry.project_id = "other-project".into();
    let mut other_osv = row("osv-bad");
    other_osv.project_id = "other-project".into();
    let rows = vec![
        row("registry-bad"),
        other_registry,
        row("osv-bad"),
        other_osv,
    ];
    for scan_number in [1, 2] {
        let result = SecurityScanService::scan_with(rows.clone(), Vec::new(), &backend);
        assert_eq!(
            backend.latest_requests.lock().unwrap().len(),
            2 * scan_number
        );
        assert_eq!(backend.osv_requests.lock().unwrap().len(), 2 * scan_number);
        assert_eq!(result.failures.len(), 4);
        for project_id in ["project-demo", "other-project"] {
            assert!(
                result
                    .failures
                    .iter()
                    .any(|failure| failure.project_id == project_id
                        && failure.request == "최신 버전 조회"
                        && failure.message == "registry unavailable")
            );
            assert!(
                result
                    .failures
                    .iter()
                    .any(|failure| failure.project_id == project_id
                        && failure.request == "OSV 취약점 조회"
                        && failure.message == "OSV unavailable")
            );
        }
    }
}

#[test]
fn progress_counts_all_rows_including_failed_requests() {
    let backend = FakeSecurity::default();
    let messages = Mutex::new(Vec::new());
    let result = SecurityScanService::scan_with_progress(
        vec![row("ok"), row("registry-bad")],
        Vec::new(),
        &backend,
        |label| messages.lock().expect("progress lock").push(label),
    );
    assert_eq!(result.dependencies.len(), 2);
    assert!(!result.failures.is_empty());
    assert_eq!(
        *messages.lock().expect("progress lock"),
        vec![
            "버전·OSV 검사 진행 중: 0/2",
            "버전·OSV 검사 진행 중: 1/2",
            "버전·OSV 검사 진행 중: 2/2",
        ]
    );
}

#[test]
fn unknown_versions_are_skipped_without_querying_or_reporting_clean_completion() {
    let mut unknown = row("unknown");
    unknown.dependency.current_version = None;
    let backend = FakeSecurity::default();
    let result = SecurityScanService::scan_with(vec![unknown], Vec::new(), &backend);
    assert!(backend.osv_requests.lock().unwrap().is_empty());
    assert!(result.findings.is_empty());
    assert!(result.failures.is_empty());
    let check = result
        .checks
        .iter()
        .find(|check| check.request == "OSV 취약점 조회")
        .unwrap();
    assert!(matches!(check.status, ScanStatus::Skipped { .. }));
    assert_eq!(check.dependency.as_ref().unwrap().name, "unknown");
}

#[test]
fn package_manager_detection_failure_is_recorded_before_audit_execution() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"packageManager":"npm@10.0.0"}"#,
    )
    .unwrap();
    fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
    let backend = FakeSecurity::default();
    let result = SecurityScanService::scan_with(Vec::new(), vec![project(dir.path())], &backend);
    assert!(backend.managers.lock().unwrap().is_empty());
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].request, "Node audit 준비");
    assert!(matches!(result.checks[0].status, ScanStatus::Failed(_)));
}

#[test]
fn missing_package_manager_is_a_skipped_check() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    let result = SecurityScanService::scan_with(
        Vec::new(),
        vec![project(dir.path())],
        &FakeSecurity::default(),
    );
    assert!(result.failures.is_empty());
    assert_eq!(result.checks.len(), 1);
    assert!(matches!(
        result.checks[0].status,
        ScanStatus::Skipped { .. }
    ));
}

#[test]
fn aggregator_merges_backend_results_without_losing_versions_or_project_identity() {
    let mut aggregator = SecurityAggregator::default();
    let first = row("ok");
    let mut second = first.clone();
    second.dependency.current_version = Some("1.1.0".into());
    let mut other_project = first.clone();
    other_project.project_id = "other-project".into();
    for row in [first.clone(), first, second, other_project] {
        aggregator.add_dependency(
            row,
            vec![vulnerability("shared", Severity::High)],
            Vec::new(),
        );
    }
    aggregator.add_audit(
        &project(Path::new("unused")),
        "npm audit",
        Ok(vec![
            AuditFinding {
                current_version: None,
                package_name: "ok".into(),
                vulnerability: vulnerability("shared", Severity::High),
            },
            AuditFinding {
                current_version: Some("3.0.0".into()),
                package_name: "transitive".into(),
                vulnerability: vulnerability("critical", Severity::Critical),
            },
        ]),
    );
    let result = aggregator.finish();
    assert_eq!(result.dependencies.len(), 4);
    assert_eq!(result.findings.len(), 4);
    assert_eq!(
        result.findings[0].vulnerability.severity,
        Severity::Critical
    );
    assert!(
        result
            .findings
            .iter()
            .all(|finding| finding.current_version.is_some())
    );
    assert!(
        result
            .findings
            .iter()
            .any(|finding| finding.project_id == "other-project")
    );
    assert_eq!(result.checks[0].status, ScanStatus::Completed);
}
