use deppilot_core::{UpdateKind, classify_update};

#[test]
fn classifies_updates() {
    assert_eq!(classify_update("1.2.3", "2.0.0"), UpdateKind::Major);
    assert_eq!(classify_update("1.2.3", "1.3.0"), UpdateKind::Minor);
    assert_eq!(classify_update("1.2.3", "1.2.4"), UpdateKind::Patch);
    assert_eq!(classify_update("2.0.0", "1.9.0"), UpdateKind::UpToDate);
}
