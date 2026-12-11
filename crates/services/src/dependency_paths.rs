use crate::{remote, sftp::Sftp, ssh};
use deppilot_core::{PackageManager, detect_package_manager, process::hidden_command};
use deppilot_integrations::cargo_paths;
use deppilot_storage::config::SshProject;
use serde_json::Value;
use std::{fs, path::Path};

pub fn query_remote(
    source: &SshProject,
    package: &str,
    version: &str,
    cargo: bool,
) -> Result<String, String> {
    if package.is_empty() || package.starts_with('-') {
        return Err("Invalid dependency name".into());
    }
    if cargo {
        if version.trim().is_empty() {
            return Err("No installed version is available for this finding".into());
        }
        let tree = remote::text(
            source,
            &source.path,
            &remote::args(&[
                "cargo",
                "tree",
                "--workspace",
                "--target",
                "all",
                "--locked",
                "--invert",
                &format!("{package}@{version}"),
                "--edges",
                "normal,build,dev",
                "--charset",
                "ascii",
                "--color",
                "never",
            ]),
        );
        if let Ok(tree) = &tree
            && !tree.trim().is_empty()
        {
            return Ok(tree.clone());
        }
        let mut client = Sftp::connect(source)?;
        let lock =
            String::from_utf8(client.read(&ssh::join(&source.path, "Cargo.lock"), 8_388_608)?)
                .map_err(|e| e.to_string())?;
        return cargo_tree_or_lock(tree, &lock, package, version);
    }
    let mut client = Sftp::connect(source)?;
    let manager = remote::manager(&mut client, &source.path)?;
    if manager == "npm" || manager == "pnpm" {
        let args = if manager == "npm" {
            remote::args(&["npm", "ls", package, "--all", "--json"])
        } else {
            remote::args(&["pnpm", "list", "--depth", "Infinity", "--json"])
        };
        let output = remote::output(source, &source.path, &args)?;
        let value: Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("{e}: {}", String::from_utf8_lossy(&output.stderr)))?;
        let paths = extract_paths(&value, package, version);
        if paths.is_empty() {
            return Err("No matching installed dependency path was found".into());
        }
        return Ok(paths.join("\n"));
    }
    if manager == "yarn"
        && remote::text(source, &source.path, &remote::args(&["yarn", "--version"]))?
            .starts_with("1.")
    {
        let text = remote::text(
            source,
            &source.path,
            &remote::args(&["yarn", "why", package, "--json"]),
        )?;
        return classic_yarn_paths(&text, package, version);
    }
    let mut paths = Vec::new();
    for version in version.split(',').map(str::trim) {
        let selector = if version.is_empty() {
            package.into()
        } else {
            format!("{package}@{version}")
        };
        let mut args = vec![manager.clone(), "why".into(), selector];
        if manager == "yarn" {
            args.extend(remote::args(&["--recursive", "--peers"]));
        }
        paths.push(remote::text(source, &source.path, &args)?);
    }
    Ok(paths.join("\n\n"))
}

pub fn query(root: &Path, package: &str, version: &str, cargo: bool) -> Result<String, String> {
    if cargo && version.trim().is_empty() {
        return Err("No installed version is available for this finding.".into());
    }
    if cargo {
        let output = hidden_command("cargo")
            .current_dir(root)
            .args([
                "tree",
                "--workspace",
                "--target",
                "all",
                "--locked",
                "--invert",
                &format!("{package}@{version}"),
                "--edges",
                "normal,build,dev",
                "--charset",
                "ascii",
                "--color",
                "never",
            ])
            .output();
        let tree = output
            .map_err(|error| error.to_string())
            .and_then(|output| {
                if output.status.success() {
                    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
                } else {
                    Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
                }
            });
        if let Ok(tree) = &tree
            && !tree.is_empty()
        {
            return Ok(tree.clone());
        }
        let lock = fs::read_to_string(root.join("Cargo.lock")).map_err(|e| {
            format!(
                "{}\nCannot read Cargo.lock fallback: {e}",
                tree.as_ref()
                    .err()
                    .map(String::as_str)
                    .unwrap_or("Cargo did not report an active dependency path")
            )
        })?;
        return cargo_tree_or_lock(tree, &lock, package, version);
    }
    let manager = detect_package_manager(root)
        .map_err(|error| error.to_string())?
        .ok_or("No supported package manager was detected.")?;
    if matches!(manager, PackageManager::Yarn | PackageManager::Bun) {
        return query_why(root, manager, package, version);
    }
    if version.trim().is_empty() {
        return Err("No installed version is available for this finding.".into());
    }
    let executable = if cfg!(windows) {
        format!("{}.cmd", manager.as_str())
    } else {
        manager.as_str().to_owned()
    };
    let mut command = hidden_command(executable);
    command.current_dir(root);
    match manager {
        PackageManager::Npm => {
            command.args(["ls", package, "--all", "--json"]);
        }
        PackageManager::Pnpm => {
            command.args(["list", "--depth", "Infinity", "--json"]);
        }
        _ => return Err("Dependency paths currently support npm, pnpm and Cargo.".into()),
    }
    let output = command.output().map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
    // npm ls can return nonzero for unrelated invalid/peer dependencies.
    let paths = extract_paths(&value, package, version);
    if paths.is_empty() {
        return Err(
            "No matching installed dependency path was found. Install dependencies and scan again."
                .into(),
        );
    }
    Ok(paths.join("\n"))
}

pub fn cargo_tree_or_lock(
    tree: Result<String, String>,
    lock: &str,
    package: &str,
    version: &str,
) -> Result<String, String> {
    if let Ok(tree) = &tree
        && !tree.trim().is_empty()
    {
        return Ok(tree.clone());
    }
    cargo_paths::query(lock, package, version).map_err(|error| {
        format!(
            "{}\nCargo.lock fallback failed: {error}",
            tree.err()
                .unwrap_or_else(|| "Cargo did not report an active dependency path".into())
        )
    })
}

fn query_why(
    root: &Path,
    manager: PackageManager,
    package: &str,
    versions: &str,
) -> Result<String, String> {
    let executable = if cfg!(windows) && manager == PackageManager::Yarn {
        "yarn.cmd"
    } else {
        manager.as_str()
    };
    let classic = if manager == PackageManager::Yarn {
        let output = hidden_command(executable)
            .current_dir(root)
            .arg("--version")
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .starts_with("1.")
    } else {
        false
    };
    if classic {
        let output = hidden_command(executable)
            .current_dir(root)
            .args(["why", package, "--json"])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        return classic_yarn_paths(&String::from_utf8_lossy(&output.stdout), package, versions);
    }
    let mut paths = Vec::new();
    for version in versions.split(',').map(str::trim) {
        let selector = if version.is_empty() {
            package.to_owned()
        } else {
            format!("{package}@{version}")
        };
        let mut command = hidden_command(executable);
        command
            .current_dir(root)
            .args(["why", &selector])
            .env("NO_COLOR", "1");
        if manager == PackageManager::Yarn {
            command.args(["--recursive", "--peers"]);
        }
        let output = command.output().map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !path.is_empty() {
            paths.push(path);
        }
    }
    if paths.is_empty() {
        return Err("No matching dependency path was reported.".into());
    }
    let result = paths.join("\n\n");
    Ok(if versions.is_empty() {
        format!(
            "Audit did not identify an installed version. Showing all installed versions:\n{result}"
        )
    } else {
        result
    })
}

pub fn classic_yarn_paths(output: &str, package: &str, versions: &str) -> Result<String, String> {
    let mut selected = false;
    let mut lines = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let event: Value = serde_json::from_str(line).map_err(|error| error.to_string())?;
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        let data = event.get("data").and_then(Value::as_str).unwrap_or("");
        if kind == "error" {
            return Err(data.to_owned());
        }
        if kind == "success" {
            let locator = data
                .strip_prefix("Found \"")
                .and_then(|text| text.strip_suffix('"'))
                .unwrap_or("");
            let locator = locator.rsplit('#').next().unwrap_or(locator);
            selected = (versions.is_empty()
                && locator
                    .rsplit_once('@')
                    .is_some_and(|(name, _)| name == package))
                || versions
                    .split(',')
                    .any(|version| locator == format!("{package}@{}", version.trim()));
        }
        if selected && matches!(kind, "success" | "info" | "list") {
            lines.push(if data.is_empty() {
                event.get("data").map_or_else(String::new, Value::to_string)
            } else {
                data.to_owned()
            });
        }
    }
    if lines.is_empty() {
        return Err("No matching installed version was reported by Yarn Classic.".into());
    }
    let result = lines.join("\n");
    Ok(if versions.is_empty() {
        format!(
            "Audit did not identify an installed version. Showing all installed versions:\n{result}"
        )
    } else {
        result
    })
}

pub fn extract_paths(value: &Value, package: &str, version: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for root in value
        .as_array()
        .map_or_else(|| vec![value], |items| items.iter().collect())
    {
        let name = root
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("project");
        visit(root, package, version, name, &mut paths, 0);
    }
    paths.sort();
    paths.dedup();
    paths
}

fn visit(
    node: &Value,
    package: &str,
    version: &str,
    path: &str,
    paths: &mut Vec<String>,
    depth: usize,
) {
    if depth >= 128 {
        return;
    }
    for kind in ["dependencies", "devDependencies", "optionalDependencies"] {
        for (name, child) in node
            .get(kind)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let installed = child
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let current = installed.split('(').next().unwrap_or(installed);
            let next = format!("{path} → {name}@{current}");
            if name == package && version.split(',').any(|wanted| wanted.trim() == current) {
                paths.push(next.clone());
            }
            visit(
                child,
                package,
                version,
                &next,
                paths,
                depth.saturating_add(1),
            );
        }
    }
}
