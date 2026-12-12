use super::{run, shell_words, tail};
use deppilot_storage::config::SshProject;
use std::{io::Cursor, sync::atomic::AtomicBool};

#[test]
fn remote_diagnostic_tail_masks_credentials_and_partial_lines() {
    let input = format!(
        "TOKEN={}\nhttps://user:private-password@host.example/repo?token=private-query\nnormal error",
        "private-suffix".repeat(2_000)
    );
    let output = tail(Cursor::new(input)).unwrap();
    for secret in ["private-suffix", "private-password", "private-query"] {
        assert!(!output.contains(secret), "{output}");
    }
    assert!(output.contains("host.example/repo"));
    assert!(output.contains("normal error"));
}

#[test]
fn remote_command_preview_is_masked_but_shell_arguments_are_unchanged() {
    let source: SshProject =
        serde_json::from_str(r#"{"host":"unused.example","path":"/srv/app"}"#).unwrap();
    let args = vec!["npm".into(), "--token".into(), "private-token".into()];
    assert!(shell_words(&args).contains("private-token"));
    let result = run(
        &source,
        "/srv/app",
        &args,
        "token=private-label",
        &AtomicBool::new(true),
    )
    .unwrap();
    assert!(!result.command.contains("private-token"));
    assert!(!result.label.contains("private-label"));
    assert!(result.cancelled);
}
