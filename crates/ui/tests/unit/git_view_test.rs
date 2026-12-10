use super::*;

fn file(path: &str) -> ChangedFile {
    ChangedFile {
        path: path.into(),
        status: 'M',
    }
}

#[test]
fn refresh_preserves_selection_in_the_correct_staging_area() {
    let unstaged = [file("first"), file("both")];
    let staged = [file("both")];
    assert_eq!(
        refreshed_selection(Some("both".into()), true, &unstaged, &staged),
        (Some("both".into()), true)
    );
    assert_eq!(
        refreshed_selection(Some("both".into()), false, &unstaged, &staged),
        (Some("both".into()), false)
    );
}

#[test]
fn refresh_replaces_missing_selection_and_clears_clean_repository() {
    assert_eq!(
        refreshed_selection(
            Some("gone".into()),
            true,
            &[file("first")],
            &[file("staged")]
        ),
        (Some("first".into()), false)
    );
    assert_eq!(
        refreshed_selection(None, false, &[], &[file("staged")]),
        (Some("staged".into()), true)
    );
    assert_eq!(
        refreshed_selection(Some("gone".into()), true, &[], &[]),
        (None, false)
    );
}
