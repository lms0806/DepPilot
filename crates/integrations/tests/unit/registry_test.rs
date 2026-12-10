use super::{BlockingClient, Ecosystem, RegistryError, latest_blocking_at, versions_blocking_at};
use crate::http_fixture::MockHttp;
use std::time::Duration;

fn client() -> BlockingClient {
    BlockingClient::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("test HTTP client")
}

#[test]
fn http_failures_do_not_become_missing_or_successful_versions() {
    for status in [404, 429, 500] {
        let server = MockHttp::new(status, r#"{"version":"9.9.9"}"#, false);
        let result = latest_blocking_at(&client(), Ecosystem::Npm, &server.url);
        assert!(
            matches!(result, Err(RegistryError::Http(error)) if error.status().map(|value| value.as_u16()) == Some(status))
        );
    }
}

#[test]
fn malformed_json_and_missing_version_are_distinct_errors() {
    let server = MockHttp::new(200, "{truncated", false);
    assert!(
        matches!(latest_blocking_at(&client(), Ecosystem::Npm, &server.url), Err(RegistryError::Http(error)) if error.is_decode())
    );
    for body in ["{}", r#"{"version":null}"#, r#"{"version":42}"#] {
        let server = MockHttp::new(200, body, false);
        assert!(matches!(
            latest_blocking_at(&client(), Ecosystem::Npm, &server.url),
            Err(RegistryError::NotFound)
        ));
    }
}

#[test]
fn stalled_response_returns_timeout_for_a_configured_client() {
    let server = MockHttp::new(200, "{}", true);
    assert!(
        matches!(latest_blocking_at(&client(), Ecosystem::Npm, &server.url), Err(RegistryError::Http(error)) if error.is_timeout())
    );
    assert!(server.request().starts_with("GET /test HTTP/1.1"));
}

#[test]
fn response_mapping_supports_npm_and_crates_and_sends_user_agent() {
    for (ecosystem, body) in [
        (Ecosystem::Npm, r#"{"version":"2.0.0"}"#),
        (
            Ecosystem::Cargo,
            r#"{"crate":{"max_stable_version":"2.0.0"}}"#,
        ),
    ] {
        let server = MockHttp::new(200, body, false);
        assert_eq!(
            latest_blocking_at(&client(), ecosystem, &server.url).unwrap(),
            "2.0.0"
        );
        assert!(
            server
                .request()
                .to_ascii_lowercase()
                .contains("user-agent: deppilot/")
        );
    }
}

#[test]
fn version_catalog_excludes_deprecated_npm_and_yanked_cargo_releases() {
    for (ecosystem, body) in [
        (
            Ecosystem::Npm,
            r#"{"versions":{"1.2.3":{},"1.2.4":{"deprecated":""},"2.0.0":{"deprecated":"unsafe"}}}"#,
        ),
        (
            Ecosystem::Cargo,
            r#"{"versions":[{"num":"1.2.3","yanked":false},{"num":"1.2.4","yanked":false},{"num":"2.0.0","yanked":true}]}"#,
        ),
    ] {
        let server = MockHttp::new(200, body, false);
        let mut versions = versions_blocking_at(&client(), ecosystem, &server.url).unwrap();
        versions.sort();
        assert_eq!(versions, vec!["1.2.3", "1.2.4"]);
    }
}

#[test]
fn invalid_version_catalogs_and_http_failures_block_target_resolution() {
    for ecosystem in [Ecosystem::Npm, Ecosystem::Cargo] {
        for body in ["{}", r#"{"versions":null}"#, "{broken"] {
            let server = MockHttp::new(200, body, false);
            assert!(versions_blocking_at(&client(), ecosystem, &server.url).is_err());
        }
        let server = MockHttp::new(503, "{}", false);
        assert!(versions_blocking_at(&client(), ecosystem, &server.url).is_err());
    }
}
