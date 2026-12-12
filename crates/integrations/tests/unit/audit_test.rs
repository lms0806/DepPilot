use super::*;
use serde_json::json;
use std::process::ExitStatus;

#[test]
fn audit_error_diagnostics_mask_credentials_without_changing_parsed_reports() {
    let mut result = output(1, b"invalid-json");
    result.stderr = b"failed https://user:private@registry.example/?token=private-query".to_vec();
    let error = command_result(&result, parse_npm).unwrap_err().to_string();
    assert!(!error.contains("user:private"));
    assert!(!error.contains("private-query"));
    assert!(error.contains("registry.example"));
}

fn output(code: u32, stdout: &[u8]) -> Output {
    #[cfg(windows)]
    let status = {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code)
    };
    #[cfg(unix)]
    let status = {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(i32::try_from(code).unwrap() << 8)
    };
    Output {
        status,
        stdout: stdout.to_vec(),
        stderr: b"audit-stderr-marker".to_vec(),
    }
}

#[test]
fn error_json_is_failure_even_with_zero_exit_or_report_fields() {
    for code in [0, 1] {
        let report = json!({"error": {"code": "ENOAUDIT", "summary": "registry unavailable"}, "vulnerabilities": {}});
        let result = command_result(
            &output(code, &serde_json::to_vec(&report).unwrap()),
            parse_npm,
        );
        let error = result.unwrap_err().to_string();
        assert!(error.contains("ENOAUDIT"));
        assert!(error.contains("registry unavailable"));
        if code != 0 {
            assert!(error.contains("audit-stderr-marker"));
        }
    }
}

#[test]
fn only_successful_valid_empty_reports_are_clean() {
    let npm_parser: fn(&Value) -> Result<Vec<AuditFinding>, AuditError> = parse_npm;
    for (report, parse) in [
        (json!({"vulnerabilities": {}}), npm_parser),
        (
            json!({"vulnerabilities": {"list": []}, "warnings": {}}),
            parse_cargo,
        ),
    ] {
        let bytes = serde_json::to_vec(&report).unwrap();
        assert!(
            command_result(&output(0, &bytes), parse)
                .unwrap()
                .is_empty()
        );
        let error = command_result(&output(1, &bytes), parse)
            .unwrap_err()
            .to_string();
        assert!(error.contains("audit-stderr-marker"));
    }
}

#[test]
fn nonzero_exit_preserves_valid_findings_for_both_report_formats() {
    let npm = json!({"vulnerabilities": {"demo": {"severity": "high", "via": ["indirect"]}}});
    // pnpm can use severity-dependent exit codes rather than only exit code 1.
    for code in [0, 1, 8] {
        let findings =
            command_result(&output(code, &serde_json::to_vec(&npm).unwrap()), parse_npm).unwrap();
        assert_eq!(findings.len(), 1);
    }
    let cargo = json!({"vulnerabilities": {"list": [{"advisory": {"id": "RUSTSEC-demo"}, "package": {"name": "demo"}}]}});
    assert_eq!(
        command_result(
            &output(1, &serde_json::to_vec(&cargo).unwrap()),
            parse_cargo
        )
        .unwrap()
        .len(),
        1
    );
}

#[test]
fn invalid_json_and_invalid_schema_never_become_clean_results() {
    for code in [0, 1] {
        for bytes in [b"not JSON".as_slice(), b"{}", b"null", b"[]"] {
            assert!(command_result(&output(code, bytes), parse_npm).is_err());
            assert!(command_result(&output(code, bytes), parse_cargo).is_err());
        }
    }
}
