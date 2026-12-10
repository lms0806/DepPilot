use deppilot_core::{DependencyKind, Ecosystem};
use deppilot_services::{models::SelectedUpdate, update::execute_cargo_updates_with};
use std::fs;

#[test]
fn cargo_targets_use_exact_requirements_for_members_and_workspace_dependencies() {
    for workspace in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let manifest = directory.path().join("Cargo.toml");
        fs::write(&manifest, "[workspace.dependencies]\ndemo = { version = \"1.2.3\", features = [\"derive\"], default-features = false }\n").unwrap();
        let updates = vec![SelectedUpdate {
            pin_version: true,
            current_version: Some("1.2.3".into()),
            name: "demo".into(),
            version: "1.2.9".into(),
            kind: DependencyKind::Direct,
            ecosystem: Ecosystem::Cargo,
            manifest_path: Some(manifest.clone()),
            cargo_workspace: workspace,
        }];
        let mut commands = Vec::new();
        execute_cargo_updates_with(&updates, |command, _| {
            commands.push(
                command
                    .get_args()
                    .map(|value| value.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(commands.len(), 1);
        if workspace {
            assert_eq!(
                &commands[0][..5],
                &["update", "-p", "demo@1.2.3", "--precise", "1.2.9"]
            );
            let result = fs::read_to_string(&manifest).unwrap();
            assert!(result.contains("version = \"=1.2.9\""));
            assert!(result.contains("features = [\"derive\"]"));
            assert!(result.contains("default-features = false"));
        } else {
            assert_eq!(&commands[0][..2], &["add", "demo@=1.2.9"]);
        }
    }
}

#[test]
fn cargo_runner_failure_propagates_to_the_transaction_boundary() {
    let updates = vec![SelectedUpdate {
        pin_version: true,
        current_version: Some("1.2.3".into()),
        name: "demo".into(),
        version: "1.2.9".into(),
        kind: DependencyKind::Development,
        ecosystem: Ecosystem::Cargo,
        manifest_path: Some("Cargo.toml".into()),
        cargo_workspace: false,
    }];
    let result = execute_cargo_updates_with(&updates, |command, _| {
        assert!(command.get_args().any(|arg| arg == "--dev"));
        Err("cargo failed".into())
    });
    assert_eq!(result.unwrap_err(), "cargo failed");
}
