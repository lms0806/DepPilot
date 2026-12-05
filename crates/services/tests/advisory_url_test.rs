use deppilot_services::security::https_advisory_url;

#[test]
fn allows_https_advisories_and_preserves_path_query_and_fragment() {
    for url in [
        "https://osv.dev/vulnerability/GHSA-demo",
        "https://github.com/advisories/GHSA-demo?source=osv#details",
        "https://rustsec.org/advisories/RUSTSEC-2026-0001.html",
    ] {
        assert_eq!(https_advisory_url(url).as_deref(), Some(url));
    }
}

#[test]
fn http_and_other_schemes_are_never_browser_links() {
    for url in [
        "http://osv.dev/vulnerability/GHSA-demo",
        "HTTP://github.com/advisories/GHSA-demo",
        "javascript:alert(1)",
        "data:text/html,example",
        "file:///C:/Windows/system.ini",
        "ftp://example.com/advisory",
        "mailto:security@example.com",
    ] {
        assert!(https_advisory_url(url).is_none(), "must reject {url}");
    }
}

#[test]
fn rejects_missing_host_invalid_urls_and_https_text_inside_other_schemes() {
    for url in [
        "",
        "https://",
        "https://?advisory=1",
        "https://invalid host/advisory",
        "/advisories/example",
        "//example.com/advisory",
        "not a URL",
        "http://example.com/https://advisory",
        "javascript:https://example.com",
    ] {
        assert!(https_advisory_url(url).is_none(), "must reject {url}");
    }
}

#[test]
fn normalizes_valid_https_scheme_and_host_before_opening() {
    assert_eq!(
        https_advisory_url("HTTPS://EXAMPLE.COM/advisory").as_deref(),
        Some("https://example.com/advisory")
    );
}
