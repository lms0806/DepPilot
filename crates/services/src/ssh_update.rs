use crate::{
    models::{ProjectUpgradePlan, SelectedUpdate},
    remote, remote_validation,
    sftp::Sftp,
    ssh,
    ssh_transaction::Transaction,
    update,
};
use deppilot_core::{DependencyKind, Ecosystem};
use deppilot_integrations::npm;
use deppilot_integrations::validation::ProjectValidationResult;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use toml_edit::{DocumentMut, Item, Value as TomlValue};

pub fn payload(
    plan: &ProjectUpgradePlan,
    files: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let source = plan.project.ssh.as_ref().ok_or("Missing SSH connection")?;
    let prefix = format!("{}/", source.path.trim_end_matches('/'));
    let mut edits = serde_json::Map::new();
    let mut updates = Vec::new();
    for update in &plan.updates {
        let manifest = update
            .manifest_path
            .as_ref()
            .ok_or("Scan this remote project again before updating")?
            .to_string_lossy()
            .replace('\\', "/");
        let relative = manifest
            .strip_prefix(&prefix)
            .ok_or("Remote manifest is outside the selected folder")?;
        if relative
            .split('/')
            .any(|part| part == ".." || part.is_empty())
        {
            return Err("Invalid remote manifest path".into());
        }
        let before = files
            .get(relative)
            .ok_or("Remote manifest no longer exists; scan again")?;
        if update.name.starts_with('-')
            || update.name.is_empty()
            || update.version.starts_with('-')
            || update.version.is_empty()
        {
            return Err("Invalid remote update target".into());
        }
        let mut after = edits
            .get(&manifest)
            .and_then(|entry: &Value| entry.get("after"))
            .and_then(Value::as_str)
            .unwrap_or(before)
            .to_owned();
        if update.cargo_workspace {
            let mut document = after
                .parse::<DocumentMut>()
                .map_err(|error| error.to_string())?;
            let dependency = document
                .get_mut("workspace")
                .and_then(Item::as_table_mut)
                .and_then(|table| table.get_mut("dependencies"))
                .and_then(Item::as_table_like_mut)
                .and_then(|table| table.get_mut(&update.name))
                .ok_or("Workspace dependency was not found")?;
            let version = if update.pin_version {
                format!("={}", update.version)
            } else {
                update.version.clone()
            };
            match dependency {
                Item::Value(TomlValue::String(_)) => *dependency = toml_edit::value(version),
                Item::Value(TomlValue::InlineTable(table)) => {
                    table.insert("version", TomlValue::from(version));
                }
                Item::Table(table) => {
                    table["version"] = toml_edit::value(version);
                }
                _ => return Err("Unsupported workspace dependency format".into()),
            }
            after = document.to_string();
            if update.current_version.is_none() {
                return Err("Current Cargo version is missing; scan again".into());
            }
        } else if update.ecosystem == Ecosystem::Npm {
            let mut manifest: Value = serde_json::from_str(&after).map_err(|e| e.to_string())?;
            let section = match update.kind {
                DependencyKind::Direct => "dependencies",
                DependencyKind::Development => "devDependencies",
                _ => return Err("Unsupported Node dependency kind".into()),
            };
            let entry = manifest
                .get_mut(section)
                .and_then(Value::as_object_mut)
                .and_then(|deps| deps.get_mut(&update.name))
                .ok_or("Node dependency was not found")?;
            let requirement = entry.as_str().ok_or("Node requirement is not a string")?;
            let target =
                npm::update_requirement(requirement, &update.version).map_err(|e| e.to_string())?;
            *entry = Value::String(if update.pin_version {
                update.version.clone()
            } else {
                target
            });
            after = format!(
                "{}\n",
                serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?
            );
        }
        let kind = match update.kind {
            DependencyKind::Direct => "direct",
            DependencyKind::Development => "dev",
            DependencyKind::Build => "build",
            DependencyKind::Transitive => {
                return Err("Transitive dependencies cannot be updated directly".into());
            }
        };
        edits.insert(manifest.clone(), json!({"before":before,"after":after}));
        updates.push(json!({"manifest":manifest,"name":update.name,"version":update.version,"current":update.current_version,"cargo":update.ecosystem==Ecosystem::Cargo,"workspace":update.cargo_workspace,"pin":update.pin_version,"kind":kind}));
    }
    Ok(json!({"root":source.path,"edits":edits,"updates":updates}))
}

pub fn execute(
    plan: &ProjectUpgradePlan,
    cancel: &Arc<AtomicBool>,
    mut progress: impl FnMut(&str),
) -> ProjectValidationResult {
    let mut result = ProjectValidationResult {
        project_name: plan.project.name.clone(),
        project_path: plan.project.path.clone(),
        commands: Vec::new(),
        error: None,
    };
    let outcome = (|| {
        let source = plan.project.ssh.as_ref().ok_or("Missing SSH connection")?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Remote update cancelled".into());
        }
        progress("SSH: checking files and creating backups");
        let mut client = Sftp::connect(source)?;
        let files = ssh::snapshot_with(&mut client, &source.path)?;
        let request = payload(plan, &files)?;
        let mut transaction = Transaction::begin(source, &mut client, &files)?;
        let update_result = (|| {
            for (path, edit) in request
                .get("edits")
                .and_then(Value::as_object)
                .ok_or("Missing edits")?
            {
                let before = edit
                    .get("before")
                    .and_then(Value::as_str)
                    .ok_or("Missing expected manifest")?;
                let current =
                    String::from_utf8(client.read(path, 8_388_608)?).map_err(|e| e.to_string())?;
                if current.trim_start_matches('\u{feff}') != before {
                    return Err("Remote manifest changed; scan again".into());
                }
                let after = edit
                    .get("after")
                    .and_then(Value::as_str)
                    .ok_or("Missing updated manifest")?;
                if before != after {
                    client.write(path, after.as_bytes())?;
                }
            }
            let mut installed = BTreeSet::new();
            for update in &plan.updates {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Remote update cancelled".into());
                }
                let manifest = update
                    .manifest_path
                    .as_ref()
                    .ok_or("Missing remote manifest")?
                    .to_string_lossy()
                    .replace('\\', "/");
                let folder = remote::parent(&manifest);
                if update.ecosystem == Ecosystem::Npm && !installed.insert(folder.clone()) {
                    continue;
                }
                let args = update_command(update, &manifest, &mut client, &folder)?;
                progress(&format!("SSH: {} · {}", plan.project.name, update.name));
                let checked =
                    remote::run(source, &folder, &args, "Remote dependency update", cancel)?;
                let passed = checked.success;
                result.commands.push(checked);
                if !passed {
                    return Err("Remote update failed or was cancelled".into());
                }
            }
            update::verify_pinned_versions(plan)?;
            let validation = remote_validation::run(&plan.project, cancel, true, &mut progress);
            let passed = validation.succeeded();
            result.commands.extend(validation.commands);
            if !passed {
                return Err(validation
                    .error
                    .unwrap_or_else(|| "Remote validation failed".into()));
            }
            Ok::<(), String>(())
        })();
        match update_result {
            Ok(()) => transaction.finish(),
            Err(error) => {
                // A disconnected SSH command may still be running: never restore over it.
                if error.contains("termination is unconfirmed") {
                    return Err(format!(
                        "{error}\nBackups retained at {}",
                        transaction.retain()
                    ));
                }
                transaction
                    .rollback(&mut client)
                    .map_err(|restore| format!("{error}\n{restore}"))?;
                return Err(format!("{error}\nRemote manifests and lockfiles restored"));
            }
        }
        Ok::<(), String>(())
    })();
    if let Err(error) = outcome {
        result.error = Some(error);
    }
    result
}

pub fn update_command(
    update: &SelectedUpdate,
    manifest: &str,
    client: &mut Sftp,
    folder: &str,
) -> Result<Vec<String>, String> {
    if update.ecosystem == Ecosystem::Cargo {
        if update.cargo_workspace {
            return Ok(vec![
                "cargo".into(),
                "update".into(),
                "-p".into(),
                format!(
                    "{}@{}",
                    update.name,
                    update
                        .current_version
                        .as_deref()
                        .ok_or("Missing current Cargo version")?
                ),
                "--precise".into(),
                update.version.clone(),
                "--manifest-path".into(),
                manifest.into(),
            ]);
        }
        let requirement = if update.pin_version {
            format!("={}", update.version)
        } else {
            update.version.clone()
        };
        let mut args = vec![
            "cargo".into(),
            "add".into(),
            format!("{}@{requirement}", update.name),
            "--manifest-path".into(),
            manifest.into(),
        ];
        if update.kind == DependencyKind::Development {
            args.push("--dev".into());
        }
        if update.kind == DependencyKind::Build {
            args.push("--build".into());
        }
        return Ok(args);
    }
    let manager = remote::manager(client, folder)?;
    let mut args = vec![manager.clone(), "install".into()];
    if manager == "pnpm" {
        args.push("--no-frozen-lockfile".into());
    }
    if manager == "yarn" {
        args = vec![
            "env".into(),
            "YARN_ENABLE_IMMUTABLE_INSTALLS=false".into(),
            "yarn".into(),
            "install".into(),
        ];
    }
    Ok(args)
}
