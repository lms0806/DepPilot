use deppilot_core::{UpdateKind, classify_update, summarize_updates};

#[test]
fn classifies_updates() {
    assert_eq!(classify_update("1.2.3", "2.0.0"), UpdateKind::Major);
    assert_eq!(classify_update("1.2.3", "1.3.0"), UpdateKind::Minor);
    assert_eq!(classify_update("1.2.3", "1.2.4"), UpdateKind::Patch);
    assert_eq!(classify_update("2.0.0", "1.9.0"), UpdateKind::UpToDate);
}

#[test]
fn summarizes_only_available_updates_by_kind() {
    let summary = summarize_updates([
        UpdateKind::Major,
        UpdateKind::Major,
        UpdateKind::Minor,
        UpdateKind::Patch,
        UpdateKind::PreRelease,
        UpdateKind::UpToDate,
        UpdateKind::Unknown,
    ]);

    assert_eq!(summary.total, 5);
    assert_eq!(summary.major, 2);
    assert_eq!(summary.minor, 1);
    assert_eq!(summary.patch, 1);
    assert_eq!(summary.pre_release, 1);
}

#[test]
fn classifies_pre_release_and_invalid_versions() {
    assert_eq!(
        classify_update("1.2.3", "1.3.0-beta.1"),
        UpdateKind::PreRelease
    );
    assert_eq!(classify_update("invalid", "1.0.0"), UpdateKind::Unknown);
}
