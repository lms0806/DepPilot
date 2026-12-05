use super::{BlockingClient, OsvError, query_blocking_at};
use crate::http_fixture::MockHttp;
use deppilot_core::{Dependency, DependencyKind, Ecosystem};
use std::time::Duration;

fn client() -> BlockingClient {
    BlockingClient::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("test HTTP client")
}

fn dependency() -> Dependency {
    Dependency {
        name: "@scope/demo".into(),
        ecosystem: Ecosystem::Npm,
        requirement: "^1.0.0".into(),
        current_version: Some("1.0.0".into()),
        kind: DependencyKind::Direct,
    }
}

#[test]
fn rate_limit_and_server_errors_are_not_clean_security_results() {
    for status in [429, 500] {
        let server = MockHttp::new(status, "{}", false);
        assert!(
            matches!(query_blocking_at(&client(), &server.url, &dependency()), Err(OsvError::Http(error)) if error.status().map(|value| value.as_u16()) == Some(status))
        );
    }
}

#[test]
fn malformed_json_and_invalid_vulnerability_schema_are_errors() {
    for body in [
        "{broken",
        r#"{"vulns":[{"summary":"missing id"}]}"#,
        r#"{"vulns":{}}"#,
    ] {
        let server = MockHttp::new(200, body, false);
        assert!(
            matches!(query_blocking_at(&client(), &server.url, &dependency()), Err(OsvError::Http(error)) if error.is_decode())
        );
    }
}

#[test]
fn stalled_osv_response_returns_timeout_for_a_configured_client() {
    let server = MockHttp::new(200, "{}", true);
    assert!(
        matches!(query_blocking_at(&client(), &server.url, &dependency()), Err(OsvError::Http(error)) if error.is_timeout())
    );
    assert!(server.request().starts_with("POST /test HTTP/1.1"));
}

#[test]
fn missing_installed_version_skips_http_request() {
    let mut dependency = dependency();
    dependency.current_version = None;
    assert!(
        query_blocking_at(&client(), "invalid-url-that-must-not-be-used", &dependency)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn valid_empty_response_is_clean_and_query_contains_exact_installed_package() {
    let server = MockHttp::new(200, r#"{"vulns":[]}"#, false);
    assert!(
        query_blocking_at(&client(), &server.url, &dependency())
            .unwrap()
            .is_empty()
    );
    let request = server.request();
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    let query: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(query["version"], "1.0.0");
    assert_eq!(query["package"]["name"], "@scope/demo");
    assert_eq!(query["package"]["ecosystem"], "npm");
}
