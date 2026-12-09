use deppilot_core::Severity;
use deppilot_integrations::audit::{parse_cargo, parse_npm};
use serde_json::json;

#[test]
fn parses_pnpm_advisories_and_clean_reports() {
    let findings = parse_npm(&json!({"advisories": {"123": {
        "module_name": "demo", "severity": "high", "title": "Example issue",
        "github_advisory_id": "GHSA-demo", "cves": ["CVE-2026-1234"],
        "url": "https://example.com/advisory", "overview": "Details",
        "vulnerable_versions": "<2.0.0", "patched_versions": ">=2.0.0"
    }}}))
    .unwrap();
    assert_eq!(findings.len(), 1);
    let finding = findings.first().unwrap();
    assert_eq!(finding.package_name, "demo");
    assert_eq!(finding.vulnerability.severity, Severity::High);
    assert_eq!(finding.vulnerability.fixed_versions, [">=2.0.0"]);
    assert_eq!(finding.vulnerability.affected_versions, ["<2.0.0"]);
    assert_eq!(finding.vulnerability.details.as_deref(), Some("Details"));
    assert!(
        parse_npm(&json!({"advisories": {}})).unwrap().is_empty(),
        "빈 보고서는 취약점이 없어야 합니다"
    );
    assert!(
        parse_npm(&json!({"advisories": []})).is_err(),
        "잘못된 형식은 오류로 처리해야 합니다"
    );
    assert!(
        parse_npm(&json!({"advisories": {"123": {}}})).is_err(),
        "필수 항목이 없으면 오류로 처리해야 합니다"
    );
}

#[test]
fn parses_npm_audit_advisories() {
    let result = parse_npm(&json!({
        "vulnerabilities": {
            "demo": {
                "severity": "high",
                "range": "<2.0.0",
                "via": [{
                    "source": 123,
                    "title": "demo advisory",
                    "url": "https://example.com/advisory",
                    "severity": "high"
                }]
            }
        }
    }))
    .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].package_name, "demo");
    assert_eq!(result[0].vulnerability.id, "npm-123");
    assert_eq!(result[0].vulnerability.severity, Severity::High);
}

#[test]
fn parses_cargo_audit_advisories() {
    let result = parse_cargo(&json!({
        "vulnerabilities": {
            "list": [{
                "advisory": {
                    "id": "RUSTSEC-2026-0001",
                    "title": "demo advisory",
                    "url": "https://rustsec.org/advisories/RUSTSEC-2026-0001",
                    "cvss": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"
                },
                "package": { "name": "demo", "version": "1.0.0" },
                "versions": { "patched": [">=1.0.1"] }
            }]
        }
    }))
    .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].package_name, "demo");
    assert_eq!(result[0].vulnerability.severity, Severity::Critical);
    assert_eq!(result[0].vulnerability.fixed_versions, [">=1.0.1"]);
}

#[test]
fn parses_cargo_audit_informational_warnings() {
    let result = parse_cargo(&json!({
        "vulnerabilities": { "found": false, "count": 0, "list": [] },
        "warnings": {
            "unmaintained": [{
                "kind": "unmaintained",
                "package": { "name": "chrono", "version": "0.4.45" },
                "advisory": {
                    "id": "RUSTSEC-2026-0543",
                    "title": "chrono is unmaintained",
                    "aliases": [],
                    "cvss": null,
                    "url": "https://github.com/chronotope/chrono/issues/1768"
                },
                "versions": { "patched": [], "unaffected": [] }
            }]
        }
    }))
    .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].package_name, "chrono");
    assert_eq!(result[0].vulnerability.id, "RUSTSEC-2026-0543");
    assert_eq!(result[0].vulnerability.severity, Severity::Unknown);
    assert!(
        result[0]
            .vulnerability
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("unmaintained"))
    );
}

#[test]
fn rejects_missing_or_wrong_report_containers() {
    for value in [
        json!({}),
        json!(null),
        json!([]),
        json!({"error": "unavailable"}),
        json!({"vulnerabilities": null}),
    ] {
        assert!(parse_npm(&value).is_err(), "npm: {value}");
        assert!(parse_cargo(&value).is_err(), "cargo: {value}");
    }
    assert!(parse_npm(&json!({"vulnerabilities": []})).is_err());
    assert!(parse_cargo(&json!({"vulnerabilities": {"list": {}}})).is_err());
}

#[test]
fn rejects_malformed_entries_instead_of_discarding_partial_results() {
    for invalid in [
        json!(null),
        json!("invalid"),
        json!({}),
        json!({"severity": "high", "via": false}),
        json!({"severity": "high", "via": [42]}),
    ] {
        assert!(parse_npm(&json!({"vulnerabilities": {"broken": invalid}})).is_err());
    }
    let valid = json!({"advisory": {"id": "RUSTSEC-demo"}, "package": {"name": "demo"}});
    for invalid in [
        json!(null),
        json!({}),
        json!({"advisory": {"id": 42}, "package": {"name": "demo"}}),
    ] {
        assert!(parse_cargo(&json!({"vulnerabilities": {"list": [valid, invalid]}})).is_err());
    }
    for warnings in [
        json!([]),
        json!({"unmaintained": false}),
        json!({"unmaintained": [{}]}),
    ] {
        assert!(
            parse_cargo(&json!({"vulnerabilities": {"list": []}, "warnings": warnings})).is_err()
        );
    }
}
