//! Redact diagnostic text only. Never apply this to commands, files or JSON
//! before parsing: masking is deliberately lossy and is not a secret detector.
use regex::Regex;
use std::sync::OnceLock;

const MASK: &str = "[REDACTED]";
type Rules = Vec<(Regex, &'static str)>;

/// Hide common credentials while keeping diagnostic context such as URL hosts.
pub fn redact(value: &str) -> String {
    static RULES: OnceLock<Result<Rules, regex::Error>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            // Remove terminal styling before matching potentially styled secrets.
            (r"\x1b\[[0-?]*[ -/]*[@-~]", ""),
            (
                r#"(?i)([a-z][a-z0-9+.-]*://)[^\s/\?#"'<>]+@"#,
                "${1}[REDACTED]@",
            ),
            (
                r#"(?i)([?&](?:key|code)=)[^\s&#"'<>\[\]]+"#,
                "${1}[REDACTED]",
            ),
            (
                r#"(?i)(\b(?:proxy-)?authorization["']?[ \t]*[:=][ \t]*["']?)(?:(?:bearer|basic|token)[ \t]+)?[^\s"',;}\[\]]+"#,
                "${1}[REDACTED]",
            ),
            (
                r#"(?im)(\b(?:[a-z0-9_.-]*[_-])?(?:token|access[_-]?token|refresh[_-]?token|password|passwd|secret|client[_-]?secret|api[_-]?key|access[_-]?key(?:[_-]?id)?|_?auth(?:token)?|credential|signature|sig|x-amz-signature|x-amz-credential)["']?[ \t]*[:=][ \t]*)(?:"(?:\\.|[^"\\\r\n])*(?:"|$)|'(?:\\.|[^'\\\r\n])*(?:'|$)|[^\s"'&;,}\[\]<>]+)"#,
                "${1}[REDACTED]",
            ),
            (
                r#"(?im)(--(?:token|access-token|password|secret|api-key|auth-token)["']?[ \t]+)(?:"(?:\\.|[^"\\\r\n])*(?:"|$)|'(?:\\.|[^'\\\r\n])*(?:'|$)|[^\s"'\[\]]+)"#,
                "${1}[REDACTED]",
            ),
            (
                r"\b(?:gh[pousr]_|github_pat_|npm_|sk-(?:proj-|svcacct-)?)[A-Za-z0-9_-]{8,}",
                MASK,
            ),
            (r"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+", MASK),
        ]
        .into_iter()
        .map(|(pattern, replacement)| Regex::new(pattern).map(|regex| (regex, replacement)))
        .collect()
    });
    let Ok(rules) = rules else {
        // A programming error in a rule must not expose the original text.
        return MASK.into();
    };
    rules
        .iter()
        .fold(value.to_owned(), |text, (rule, replacement)| {
            rule.replace_all(&text, *replacement).into_owned()
        })
}

/// A truncated first line may have lost its credential label or URL prefix.
/// Discard that incomplete line rather than exposing an unrecognizable suffix.
pub fn redact_tail(value: &str, truncated: bool) -> String {
    let complete = if truncated {
        value.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        value
    };
    redact(complete)
}

/// Mask argument values before quoting a preview, preserving argument boundaries.
/// The returned arguments must never be used to execute a command.
pub fn redact_arguments(arguments: &[String]) -> Vec<String> {
    let mut hide_next = false;
    arguments
        .iter()
        .map(|argument| {
            if hide_next {
                hide_next = false;
                return MASK.to_owned();
            }
            if let Some((key, _)) = argument.split_once('=')
                && sensitive_key(key)
            {
                return format!("{key}={MASK}");
            }
            hide_next = argument.starts_with("--") && sensitive_key(argument);
            redact(argument)
        })
        .collect()
}

fn sensitive_key(value: &str) -> bool {
    let key = value
        .trim_start_matches('-')
        .to_ascii_lowercase()
        .replace('-', "_");
    [
        "token",
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "access_key",
        "access_key_id",
        "credential",
        "signature",
        "auth",
        "authtoken",
    ]
    .iter()
    .any(|suffix| key == *suffix || key.ends_with(&format!("_{suffix}")))
}
