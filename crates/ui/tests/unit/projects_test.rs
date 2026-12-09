use super::*;

fn project(id: &str, path: &str) -> RegisteredProject {
    RegisteredProject {
        id: id.into(),
        name: "same-name".into(),
        path: path.into(),
        enabled: true,
        detected_from: None,
    }
}

#[test]
fn completed_update_follows_identity_after_reordering() {
    let completed = project("one", "first");
    let projects = vec![project("two", "second"), completed.clone()];
    assert_eq!(registered_project_index(&projects, &completed), Some(1));
}

#[test]
fn completed_update_ignores_removed_replaced_or_relocated_registration() {
    let completed = project("one", "first");
    assert_eq!(registered_project_index(&[], &completed), None);
    assert_eq!(
        registered_project_index(&[project("two", "first")], &completed),
        None
    );
    assert_eq!(
        registered_project_index(&[project("one", "moved")], &completed),
        None
    );
}
