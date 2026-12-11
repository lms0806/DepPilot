use deppilot_services::project_git::{parse_files, validate_path};

#[test]
fn nul_status_handles_unicode_spaces_quotes_and_renames() {
    let report = "R  새 파일 -> 이름.rs\0옛 파일.rs\0 M 한글 파일.rs\0?? a\"b.txt\0";
    let staged = parse_files(report.as_bytes(), true).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged.first().unwrap().path, "새 파일 -> 이름.rs");
    let unstaged = parse_files(report.as_bytes(), false).unwrap();
    assert_eq!(unstaged.len(), 2);
    assert_eq!(unstaged.first().unwrap().path, "한글 파일.rs");
    assert_eq!(unstaged.get(1).unwrap().path, "a\"b.txt");
}
#[test]
fn partial_stage_is_visible_in_both_lists_and_malformed_status_fails() {
    assert_eq!(parse_files(b"MM file.rs\0", true).unwrap().len(), 1);
    assert_eq!(parse_files(b"MM file.rs\0", false).unwrap().len(), 1);
    assert!(
        parse_files(b"R  new\0", true).is_err(),
        "Rename must include its source"
    );
    assert!(
        parse_files(b"x\0", true).is_err(),
        "Incomplete status must fail"
    );
}
#[test]
fn remote_git_rejects_traversal_but_keeps_literal_unix_names() {
    for path in [
        "",
        "/etc/passwd",
        "../outside",
        "src/../../outside",
        "src//file",
        "a\0b",
    ] {
        assert!(
            validate_path(path).is_err(),
            "Invalid path must be rejected: {path:?}"
        );
    }
    for path in [
        "한글 파일.rs",
        "src/a'b.txt",
        "-file",
        "a\\b.rs",
        "$(echo surprise)",
    ] {
        validate_path(path).unwrap();
    }
}
