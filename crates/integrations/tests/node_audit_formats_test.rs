use deppilot_integrations::audit::{parse_node_audit, parse_yarn_lines};
use serde_json::json;

#[test]
fn parses_bun_and_modern_yarn_bulk_reports() {
    let report = json!({"demo":[{"id":123,"severity":"high","title":"Issue","vulnerable_versions":"<2.0.0","url":"https://example.com/advisory"}]});
    let findings = parse_node_audit(&report).unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings.first().unwrap().package_name, "demo");
    assert_eq!(
        findings.first().unwrap().vulnerability.affected_versions,
        ["<2.0.0"]
    );
    assert!(
        parse_node_audit(&json!({})).unwrap().is_empty(),
        "Empty registry report is clean"
    );
    assert!(
        parse_node_audit(&json!({"demo":{}})).is_err(),
        "Malformed reports must fail"
    );
    assert!(
        parse_node_audit(&json!({"error":"registry unavailable"})).is_err(),
        "Registry errors must fail"
    );
}

#[test]
fn parses_classic_yarn_json_lines_and_preserves_errors() {
    let event = json!({"type":"auditAdvisory","data":{"advisory":{"id":123,"module_name":"demo","severity":"high"}}});
    let input = format!("{event}\n{}\n", json!({"type":"auditSummary","data":{}}));
    let report = parse_yarn_lines(input.as_bytes()).unwrap();
    assert_eq!(parse_node_audit(&report).unwrap().len(), 1);
    assert!(
        parse_yarn_lines(br#"{"type":"error","data":"network failed"}"#).is_err(),
        "Yarn errors must not be treated as clean reports"
    );
    assert!(parse_yarn_lines(b"").is_err(), "Missing reports must fail");
}
