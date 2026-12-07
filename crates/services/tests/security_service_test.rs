use deppilot_core::{Dependency, DependencyKind, Ecosystem, Severity, Vulnerability};
use deppilot_integrations::audit::AuditFinding;
use deppilot_services::{
    models::DependencyRow,
    security::{SecurityBackend, SecurityScanService},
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

#[derive(Default)]
struct FakeSecurity {
    audit_error: bool,
    managers: Mutex<Vec<String>>,
}

impl SecurityBackend for FakeSecurity {
    fn latest(&self, _: Ecosystem, package: &str) -> Result<String, String> {
        if package == "registry-bad" {
            Err("registry unavailable".into())
        } else {
            Ok("2.0.0".into())
        }
    }
    fn query(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String> {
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
            package_name: "ok".into(),
            vulnerability: vulnerability("shared", Severity::High),
        }])
    }
    fn cargo_audit(&self, _: &Path) -> Result<Vec<AuditFinding>, String> {
        if self.audit_error {
            return Err("cargo audit failed".into());
        }
        Ok(vec![AuditFinding {
            package_name: "transitive".into(),
            vulnerability: vulnerability("critical", Severity::Critical),
        }])
    }
}

fn project(path: &Path) -> RegisteredProject {
    RegisteredProject {
        id: "project-demo".into(),
        name: "demo".into(),
        path: path.to_owned(),
        enabled: true,
        detected_from: None,
    }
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
