use deppilot_core::Severity;
use deppilot_integrations::osv::classify_severity;

#[test]
fn classifies_named_and_numeric_severities() {
    assert_eq!(classify_severity("CRITICAL"), Severity::Critical);
    assert_eq!(classify_severity("HIGH"), Severity::High);
    assert_eq!(classify_severity("MODERATE"), Severity::Medium);
    assert_eq!(classify_severity("3.9"), Severity::Low);
}

#[test]
fn classifies_cvss_v3_vectors() {
    assert_eq!(
        classify_severity("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"),
        Severity::Critical
    );
    assert_eq!(
        classify_severity("CVSS:3.1/AV:L/AC:H/PR:H/UI:R/S:U/C:L/I:L/A:N"),
        Severity::Low
    );
}

#[test]
fn classifies_cvss_boundary_scores_and_unknown_values() {
    assert_eq!(classify_severity("9.0"), Severity::Critical);
    assert_eq!(classify_severity("7.0"), Severity::High);
    assert_eq!(classify_severity("4.0"), Severity::Medium);
    assert_eq!(classify_severity("0.1"), Severity::Low);
    assert_eq!(classify_severity("0.0"), Severity::Unknown);
    assert_eq!(classify_severity("not-a-score"), Severity::Unknown);
}
