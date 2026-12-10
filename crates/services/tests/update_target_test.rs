use deppilot_core::{Dependency, DependencyKind, Ecosystem, Severity, Vulnerability};
use deppilot_services::{
    models::DependencyRow,
    update_target::{self, TargetBackend, UpdateTarget},
};
use std::{cell::RefCell, collections::HashMap};

struct Backend {
    versions: Vec<String>,
    findings: HashMap<String, Result<Vec<Vulnerability>, String>>,
    queries: RefCell<Vec<String>>,
    fail_versions: bool,
}

impl TargetBackend for Backend {
    fn versions(&self, _: Ecosystem, _: &str) -> Result<Vec<String>, String> {
        if self.fail_versions {
            Err("registry unavailable".into())
        } else {
            Ok(self.versions.clone())
        }
    }
    fn vulnerabilities(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String> {
        let version = dependency
            .current_version
            .clone()
            .ok_or("missing test version")?;
        self.queries.borrow_mut().push(version.clone());
        self.findings
            .get(&version)
            .cloned()
            .unwrap_or(Ok(Vec::new()))
    }
}

fn backend() -> Backend {
    Backend {
        versions: [
            "2.0.0",
            "1.3.0",
            "1.2.10",
            "1.2.9",
            "1.2.11-beta.1",
            "1.9.0-rc.1",
            "bad",
            "1.2.3",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        findings: HashMap::new(),
        queries: RefCell::new(Vec::new()),
        fail_versions: false,
    }
}

fn row() -> DependencyRow {
    DependencyRow {
        project_id: "project".into(),
        project_index: 0,
        project_name: "project".into(),
        crate_name: None,
        manifest_path: None,
        cargo_workspace: false,
        latest: Some("2.0.0".into()),
        dependency: Dependency {
            name: "demo".into(),
            ecosystem: Ecosystem::Npm,
            requirement: "^1.2.3".into(),
            current_version: Some("1.2.3".into()),
            kind: DependencyKind::Direct,
        },
    }
}

fn vulnerability(fixes: &[&str]) -> Vulnerability {
    Vulnerability {
        id: "GHSA-demo".into(),
        aliases: Vec::new(),
        summary: None,
        severity: Severity::High,
        advisory_url: None,
        details: None,
        affected_versions: Vec::new(),
        fixed_versions: fixes.iter().map(|value| (*value).to_owned()).collect(),
    }
}

#[test]
fn selects_highest_stable_patch_or_minor_using_numeric_order_for_both_ecosystems() {
    for ecosystem in [Ecosystem::Npm, Ecosystem::Cargo] {
        let mut row = row();
        row.dependency.ecosystem = ecosystem;
        for (policy, expected) in [
            (UpdateTarget::Patch, "1.2.10"),
            (UpdateTarget::Minor, "1.3.0"),
        ] {
            let result = update_target::resolve(&row, policy, "", &backend()).unwrap();
            assert_eq!(result.version, expected);
            assert!(result.pin_version);
            assert_eq!(result.ecosystem, ecosystem);
        }
    }
}

#[test]
fn zero_major_and_prerelease_currents_have_explicit_numeric_boundaries() {
    let mut row = row();
    row.dependency.current_version = Some("0.2.3".into());
    let mut backend = backend();
    backend.versions = ["0.2.4", "0.9.0", "1.0.0"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        update_target::resolve(&row, UpdateTarget::Patch, "", &backend)
            .unwrap()
            .version,
        "0.2.4"
    );
    assert_eq!(
        update_target::resolve(&row, UpdateTarget::Minor, "", &backend)
            .unwrap()
            .version,
        "0.9.0"
    );
    row.dependency.current_version = Some("0.2.4-rc.1".into());
    assert_eq!(
        update_target::resolve(&row, UpdateTarget::Patch, "", &backend)
            .unwrap()
            .version,
        "0.2.4"
    );
}

#[test]
fn exact_requires_a_published_higher_version_and_allows_explicit_prereleases() {
    for input in [" 1.2.9 ", "1.2.11-beta.1"] {
        assert_eq!(
            update_target::resolve(&row(), UpdateTarget::Exact, input, &backend())
                .unwrap()
                .version,
            input.trim()
        );
    }
    for input in ["1.2.3", "1.0.0", "9.9.9", "^1.2.9", "latest", "--flag", ""] {
        assert!(
            update_target::resolve(&row(), UpdateTarget::Exact, input, &backend()).is_err(),
            "{input}"
        );
    }
}

#[test]
fn missing_current_no_matching_release_and_registry_errors_block_planning() {
    let mut row = row();
    row.dependency.current_version = None;
    assert!(update_target::resolve(&row, UpdateTarget::Patch, "", &backend()).is_err());
    row.dependency.current_version = Some("2.0.0".into());
    assert!(update_target::resolve(&row, UpdateTarget::Minor, "", &backend()).is_err());
    let mut backend = backend();
    backend.fail_versions = true;
    assert!(
        update_target::resolve(&row, UpdateTarget::Patch, "", &backend)
            .unwrap_err()
            .contains("registry unavailable")
    );
}

#[test]
fn latest_keeps_the_existing_range_policy_and_requires_a_prior_lookup() {
    let mut row = row();
    let selected = update_target::resolve(&row, UpdateTarget::Latest, "", &backend()).unwrap();
    assert_eq!(selected.version, "2.0.0");
    assert!(!selected.pin_version);
    row.latest = None;
    assert!(update_target::resolve(&row, UpdateTarget::Latest, "", &backend()).is_err());
}

#[test]
fn security_rechecks_all_advisories_instead_of_trusting_a_single_fix_threshold() {
    let mut backend = backend();
    backend.findings.insert(
        "1.2.3".into(),
        Ok(vec![
            vulnerability(&["1.2.9", "2.0.0"]),
            vulnerability(&["1.2.10"]),
        ]),
    );
    backend
        .findings
        .insert("1.2.9".into(), Ok(vec![vulnerability(&["1.2.10"])]));
    let result = update_target::resolve(&row(), UpdateTarget::Security, "", &backend).unwrap();
    assert_eq!(result.version, "1.2.10");
    assert_eq!(*backend.queries.borrow(), vec!["1.2.3", "1.2.9", "1.2.10"]);
}

#[test]
fn security_never_treats_unknown_fixes_unpublished_fixes_or_request_failures_as_safe() {
    for fixes in [vec![], vec!["9.9.9"], vec!["1.2.11-beta.1"]] {
        let mut backend = backend();
        backend
            .findings
            .insert("1.2.3".into(), Ok(vec![vulnerability(&fixes)]));
        assert!(update_target::resolve(&row(), UpdateTarget::Security, "", &backend).is_err());
    }
    let mut backend = backend();
    assert!(update_target::resolve(&row(), UpdateTarget::Security, "", &backend).is_err());
    backend
        .findings
        .insert("1.2.3".into(), Ok(vec![vulnerability(&["1.2.9"])]));
    backend
        .findings
        .insert("1.2.9".into(), Err("OSV unavailable".into()));
    assert!(
        update_target::resolve(&row(), UpdateTarget::Security, "", &backend)
            .unwrap_err()
            .contains("OSV unavailable")
    );
}
