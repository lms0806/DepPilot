use super::*;

#[test]
fn ssh_sessions_do_not_share_root_identity_with_local_projects_or_other_sessions() {
    use deppilot_storage::config::SshProject;
    let local = project("local", "local");
    let mut remote = project("ssh-one", "/srv/app");
    remote.ssh = Some(SshProject {
        root_group: None,
        session_name: local.name.clone(),
        host: "server".into(),
        path: "/srv/app".into(),
        port: 22,
        username: "user".into(),
        private_key: None,
    });
    assert_eq!(project_root_name(&local), project_root_name(&remote));
    assert_ne!(project_root_key(&local), project_root_key(&remote));
    let mut other = remote.clone();
    other.id = "ssh-two".into();
    assert_ne!(project_root_key(&remote), project_root_key(&other));
}

fn project(id: &str, path: &str) -> RegisteredProject {
    RegisteredProject {
        ssh: None,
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
