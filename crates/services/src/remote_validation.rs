use crate::{remote, sftp::Sftp, ssh};
use deppilot_integrations::validation::ProjectValidationResult;
use deppilot_storage::config::RegisteredProject;
use std::sync::atomic::{AtomicBool, Ordering};

pub type RemoteCommands = Vec<(String, Vec<String>)>;
pub fn commands(client: &mut Sftp, folder: &str) -> Result<RemoteCommands, String> {
    let files = client.list(folder)?;
    let mut commands = Vec::new();
    if files.iter().any(|e| e.file && e.name == "package.json") {
        let package: serde_json::Value =
            serde_json::from_slice(&client.read(&ssh::join(folder, "package.json"), 8_388_608)?)
                .map_err(|e| e.to_string())?;
        let manager = remote::manager(client, folder)?;
        for label in ["build", "test", "lint"] {
            if package.get("scripts").and_then(|s| s.get(label)).is_some() {
                commands.push((
                    format!("Node {label}"),
                    vec![manager.clone(), "run".into(), label.into()],
                ));
            }
        }
    }
    if files.iter().any(|e| e.file && e.name == "Cargo.toml") {
        for label in ["check", "test", "clippy"] {
            let mut args = remote::args(&["cargo", label, "--workspace", "--locked"]);
            if label == "clippy" {
                args.extend(remote::args(&["--all-targets", "--", "-D", "warnings"]));
            }
            commands.push((format!("Cargo {label}"), args));
        }
    }
    if commands.is_empty() {
        return Err("No build/test/lint commands are available for remote validation".into());
    }
    Ok(commands)
}
pub fn run(
    project: &RegisteredProject,
    cancel: &AtomicBool,
    fail_fast: bool,
    mut progress: impl FnMut(&str),
) -> ProjectValidationResult {
    let mut result = ProjectValidationResult {
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        commands: Vec::new(),
        error: None,
    };
    let outcome = (|| {
        let source = project.ssh.as_ref().ok_or("Missing SSH connection")?;
        let mut client = Sftp::connect(source)?;
        for (label, args) in commands(&mut client, &source.path)? {
            if cancel.load(Ordering::Relaxed) {
                return Err("Remote validation cancelled".into());
            }
            progress(&label);
            let checked = remote::run(source, &source.path, &args, &label, cancel)?;
            let stop = checked.cancelled || (fail_fast && !checked.success);
            result.commands.push(checked);
            if stop {
                break;
            }
        }
        Ok::<(), String>(())
    })();
    if let Err(error) = outcome {
        result.error = Some(error);
    }
    result
}
