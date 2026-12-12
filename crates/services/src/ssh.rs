use crate::{models::DependencyRow, scan, sftp::Sftp};
use deppilot_core::redaction::redact;
use deppilot_core::{ProjectScanner, ScanOptions, process::hidden_command};
use deppilot_storage::config::{RegisteredProject, SshProject};
use std::process::Command;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path},
};

pub(crate) const FILES: &[&str] = &[
    "package.json",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "yarn.lock",
    "bun.lock",
    "Cargo.toml",
    "Cargo.lock",
];

pub fn validate(source: &SshProject) -> Result<(), String> {
    if source.port == 0 {
        return Err("SSH port must be between 1 and 65535.".into());
    }
    if !source.username.is_empty()
        && (source.host.contains('@')
            || source.username.starts_with('-')
            || !source
                .username
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch)))
    {
        return Err("Enter a valid SSH username and a host without user@ prefix.".into());
    }
    if let Some(key) = &source.private_key
        && !key.is_file()
    {
        return Err("The selected private-key file does not exist.".into());
    }
    if source.host.is_empty()
        || source.host.starts_with('-')
        || !source
            .host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "@._-:[]".contains(ch))
    {
        return Err("Enter an SSH host or user@host (SSH config aliases are supported).".into());
    }
    if !source.path.starts_with('/') || source.path.contains(['\0', '\n', '\r']) {
        return Err("Enter an absolute POSIX remote folder path, such as /srv/app.".into());
    }
    Ok(())
}

pub(crate) fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn snapshot(source: &SshProject) -> Result<BTreeMap<String, String>, String> {
    let mut client = Sftp::connect(source)?;
    snapshot_with(&mut client, &source.path)
}

pub(crate) fn snapshot_with(
    client: &mut Sftp,
    root: &str,
) -> Result<BTreeMap<String, String>, String> {
    let mut pending = vec![(String::new(), 0usize)];
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    let mut visited = 0usize;
    while let Some((relative, depth)) = pending.pop() {
        visited = visited.saturating_add(1);
        if visited > 10000 {
            return Err("Too many remote directories".into());
        }
        let base = join(root, &relative);
        for entry in client.list(&base)? {
            let path = if relative.is_empty() {
                entry.name.clone()
            } else {
                format!("{relative}/{}", entry.name)
            };
            if entry.directory
                && depth < 12
                && ![
                    ".git",
                    "node_modules",
                    "target",
                    ".next",
                    "dist",
                    "build",
                    ".cache",
                    ".yarn",
                    ".venv",
                    "vendor",
                ]
                .contains(&entry.name.as_str())
            {
                pending.push((path, depth.saturating_add(1)));
            } else if entry.file && FILES.contains(&entry.name.as_str()) {
                let bytes = client.read(&join(root, &path), 8_388_608)?;
                total = total.saturating_add(bytes.len());
                if total > 33_554_432 || files.len() >= 2048 {
                    return Err("Remote manifest size limit exceeded".into());
                }
                let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
                files.insert(path, text.trim_start_matches('\u{feff}').to_owned());
            }
        }
    }
    Ok(files)
}
pub(crate) fn join(root: &str, relative: &str) -> String {
    if relative.is_empty() {
        root.to_owned()
    } else {
        format!("{}/{}", root.trim_end_matches('/'), relative)
    }
}

pub(crate) fn transport(source: &SshProject, subsystem: bool) -> Result<Command, String> {
    validate(source)?;
    let mut command = hidden_command("ssh");
    command.arg("-p").arg(source.port.to_string());
    if !source.username.is_empty() {
        command.arg("-l").arg(&source.username);
    }
    if let Some(key) = &source.private_key {
        command
            .arg("-i")
            .arg(key)
            .args(["-o", "IdentitiesOnly=yes"]);
    }
    if subsystem {
        command.arg("-s");
    }
    command.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=10",
        "-o",
        "ServerAliveCountMax=2",
        &source.host,
    ]);
    Ok(command)
}

pub(crate) fn command(source: &SshProject, remote: &str) -> Result<Command, String> {
    let mut command = transport(source, false)?;
    command.arg(remote);
    Ok(command)
}
pub(crate) fn run_remote(source: &SshProject, remote: &str) -> Result<Vec<u8>, String> {
    let output = command(source, remote)?
        .output()
        .map_err(|error| format!("Unable to start OpenSSH: {error}"))?;
    if !output.status.success() {
        return Err(redact(&format!(
            "SSH command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

#[derive(Clone)]
pub struct RemoteDirectory {
    pub path: String,
    pub directories: Vec<String>,
    pub files: Vec<String>,
}

pub fn list_directory(source: &SshProject, path: Option<&str>) -> Result<RemoteDirectory, String> {
    let mut client = Sftp::connect(source)?;
    let root = client.realpath(path.filter(|p| !p.is_empty()).unwrap_or("."))?;
    let mut directories = Vec::new();
    let mut files = Vec::new();
    for entry in client.list(&root)? {
        if entry.directory {
            directories.push(entry.name);
        } else if entry.file {
            files.push(entry.name);
        }
    }
    directories.sort();
    files.sort();
    Ok(RemoteDirectory {
        path: root,
        directories,
        files,
    })
}

pub fn parse_directory(bytes: &[u8]) -> Result<RemoteDirectory, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let path = value
        .get("path")
        .and_then(serde_json::Value::as_str)
        .filter(|path| path.starts_with('/') && !path.contains(['\0', '\r', '\n']))
        .ok_or("Invalid remote directory path")?
        .to_owned();
    let names = |key| -> Result<Vec<String>, String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "Missing remote directory entries".to_owned())?
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .filter(|name| {
                        !name.is_empty()
                            && *name != "."
                            && *name != ".."
                            && !name.contains(['/', '\0', '\r', '\n'])
                    })
                    .map(str::to_owned)
                    .ok_or_else(|| "Invalid remote directory entry".to_owned())
            })
            .collect()
    };
    Ok(RemoteDirectory {
        path,
        directories: names("directories")?,
        files: names("files")?,
    })
}

pub fn write_snapshot(root: &Path, files: &BTreeMap<String, String>) -> Result<(), String> {
    for (relative, content) in files {
        let path = Path::new(relative);
        if relative.contains('\\')
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || !path
                .file_name()
                .is_some_and(|name| FILES.iter().any(|allowed| name == *allowed))
        {
            return Err("Remote response contains an invalid manifest path.".into());
        }
        let destination = root.join(path);
        let parent = destination.parent().ok_or("Invalid snapshot path")?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        fs::write(destination, content).map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub fn dependencies(
    index: usize,
    project: &RegisteredProject,
    source: &SshProject,
) -> (Vec<DependencyRow>, Vec<String>) {
    let result = snapshot(source).and_then(|files| parse_snapshot(index, project, &files));
    result.unwrap_or_else(|error| (Vec::new(), vec![format!("{}: {error}", project.name)]))
}

pub fn discover_projects(source: &SshProject) -> Result<Vec<String>, String> {
    discover_snapshot(source, &snapshot(source)?)
}

pub fn discover_snapshot(
    source: &SshProject,
    files: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    write_snapshot(directory.path(), files)?;
    let root = fs::canonicalize(directory.path()).map_err(|error| error.to_string())?;
    let report = ProjectScanner::new(ScanOptions::default()).scan_with_report(&root);
    if !report.warnings.is_empty() {
        return Err(
            "Some snapshot folders could not be inspected. No projects were registered.".into(),
        );
    }
    let mut paths = report
        .projects
        .into_iter()
        .map(|project| {
            let relative = project
                .path
                .strip_prefix(&root)
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            Ok(if relative.is_empty() {
                source.path.clone()
            } else {
                format!("{}/{}", source.path.trim_end_matches('/'), relative)
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if paths.is_empty() {
        paths.push(source.path.clone());
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

pub fn parse_snapshot(
    index: usize,
    project: &RegisteredProject,
    files: &BTreeMap<String, String>,
) -> Result<(Vec<DependencyRow>, Vec<String>), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    write_snapshot(directory.path(), files)?;
    let snapshot_root = fs::canonicalize(directory.path()).map_err(|error| error.to_string())?;
    let detected = ProjectScanner::new(ScanOptions::default()).scan(&snapshot_root);
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    for found in detected {
        let local = RegisteredProject {
            path: found.path.clone(),
            ssh: None,
            ..project.clone()
        };
        let (mut found_rows, mut found_errors) = scan::scan_files(index, &local, true);
        let relative = found
            .path
            .strip_prefix(&snapshot_root)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        for row in &mut found_rows {
            let manifest = row
                .manifest_path
                .as_ref()
                .map(|path| {
                    path.strip_prefix(&snapshot_root)
                        .map(|path| path.to_owned())
                })
                .transpose()
                .map_err(|error| error.to_string())?
                .unwrap_or_else(|| {
                    found
                        .path
                        .strip_prefix(&snapshot_root)
                        .unwrap_or(Path::new(""))
                        .join("package.json")
                });
            let remote_root = project
                .ssh
                .as_ref()
                .map_or(project.path.to_string_lossy().into_owned(), |source| {
                    source.path.clone()
                });
            row.manifest_path = Some(
                format!(
                    "{}/{}",
                    remote_root.trim_end_matches('/'),
                    manifest.to_string_lossy().replace('\\', "/")
                )
                .into(),
            );
            if !relative.is_empty() {
                row.crate_name = Some(match &row.crate_name {
                    Some(name) => format!("{relative}/{name}"),
                    None => relative.clone(),
                });
            }
        }
        rows.append(&mut found_rows);
        errors.append(&mut found_errors);
    }
    if rows.is_empty() && errors.is_empty() {
        errors.push("No supported manifests/lockfiles were found in the remote folder.".into());
    }
    Ok::<_, String>((rows, errors))
}
