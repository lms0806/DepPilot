use deppilot_core::redaction::redact;
use deppilot_core::redaction::redact_arguments;
use deppilot_core::{git::GitError, redaction::redact_tail};

#[test]
fn hides_url_credentials_and_sensitive_query_values() {
    let input = "failed https://alice:p%40ss@registry.example/pkg?access_token=secret%2Fvalue&version=2\nhttps://token@host.example/repo?X-Amz-Signature=signed-value";
    let output = redact(input);
    for secret in ["alice", "p%40ss", "secret%2Fvalue", "signed-value"] {
        assert!(!output.contains(secret), "{output}");
    }
    assert!(output.contains("https://[REDACTED]@registry.example/pkg"));
    assert!(output.contains("&version=2"));
    assert!(output.contains("X-Amz-Signature=[REDACTED]"));
    assert_eq!(
        redact("https://api.example/?key=private-key&code=private-code&version=2"),
        "https://api.example/?key=[REDACTED]&code=[REDACTED]&version=2"
    );
}

#[test]
fn hides_headers_environment_json_npmrc_and_command_flags() {
    for input in [
        "Authorization: Bearer private-value",
        "proxy-authorization: Basic private-value",
        "NPM_TOKEN=private-value",
        "AWS_SECRET_ACCESS_KEY=private-value",
        r#"{"api_key":"private-value", "ok":true}"#,
        "//registry.example/:_authToken=private-value",
        "password='private-value with spaces'",
        "run --token private-value --verbose",
        "run --password \"private-value with spaces\"",
        "'run' '--token' 'private-value'",
        "TOKEN=\u{1b}[31mprivate-value\u{1b}[0m",
        r#"{"password":"private-value\" private-value"}"#,
        "password=\"private-value without closing quote",
    ] {
        let output = redact(input);
        assert!(!output.contains("private-value"), "{input} -> {output}");
        assert!(output.contains("[REDACTED]"));
        assert_eq!(redact(&output), output);
    }
}

#[test]
fn command_previews_keep_secret_argument_boundaries() {
    let original = vec![
        "run".into(),
        "--token".into(),
        "private' token with spaces".into(),
        "--password=private password".into(),
        "TOKEN=private token".into(),
        "--verbose".into(),
    ];
    let preview = redact_arguments(&original);
    assert_eq!(
        preview,
        [
            "run",
            "--token",
            "[REDACTED]",
            "--password=[REDACTED]",
            "TOKEN=[REDACTED]",
            "--verbose"
        ]
    );
    assert_eq!(original[2], "private' token with spaces");
}

#[test]
fn hides_recognizable_bare_tokens_and_jwt() {
    for token in [
        "ghp_1234567890abcdef",
        "github_pat_1234567890abcdef",
        "npm_1234567890abcdef",
        "sk-proj-1234567890abcdef",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.signature",
    ] {
        assert_eq!(redact(&format!("error {token} 끝")), "error [REDACTED] 끝");
    }
}

#[test]
fn preserves_ordinary_logs_and_public_urls() {
    for input in [
        "",
        "한글 build failed: package demo v1.2.3\nexit code 1",
        "https://github.com/org/repo/issues/123?version=2&page=1",
        "ssh://git@github.com/org/repo",
    ] {
        if input.starts_with("ssh:") {
            assert_eq!(redact(input), "ssh://[REDACTED]@github.com/org/repo");
        } else {
            assert_eq!(redact(input), input);
        }
    }
}

#[test]
fn truncated_log_tail_drops_a_secret_suffix_without_its_key() {
    assert_eq!(
        redact_tail("unknown-secret-suffix\nnormal error", true),
        "normal error"
    );
    assert_eq!(redact_tail("unknown-secret-suffix", true), "");
    assert_eq!(redact_tail("normal error", false), "normal error");
    assert_eq!(
        redact_tail("partial secret\nTOKEN=private\nexit 1", true),
        "TOKEN=[REDACTED]\nexit 1"
    );
}

#[test]
fn git_error_display_masks_credentials_without_changing_error_data() {
    let original = "failed https://alice:private@host.example/repo";
    let error = GitError::Failed(original.into());
    let display = error.to_string();
    assert!(!display.contains("alice:private"));
    assert!(display.contains("host.example/repo"));
    assert!(matches!(error, GitError::Failed(value) if value == original));
}
