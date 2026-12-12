use super::english_status;

#[test]
fn diagnostic_and_status_text_mask_tokens_and_authentication_urls() {
    let secret = "failed https://user:private@registry.example/?token=private-query";
    for output in [super::diagnostic(secret), super::status(secret)] {
        assert!(!output.contains("user:private"));
        assert!(!output.contains("private-query"));
        assert!(output.contains("registry.example"));
    }
}

#[test]
fn translates_status_counts_without_translating_project_names() {
    assert_eq!(
        english_status("확인 완료: 취약점 15개, 요청 실패 0건"),
        "Check complete: 15 vulnerabilities, 0 failed requests"
    );
    assert_eq!(
        english_status("검증 실행 중: 한국어 프로젝트 · cargo test"),
        "Validating: 한국어 프로젝트 · cargo test"
    );
    assert_eq!(
        english_status("Commit 실패: original error"),
        "Commit failed: original error"
    );
}
