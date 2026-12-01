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
