use deppilot_core::Severity;
use deppilot_integrations::audit::{parse_cargo, parse_npm};
use serde_json::json;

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
