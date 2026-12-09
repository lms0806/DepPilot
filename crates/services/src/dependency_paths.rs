use deppilot_core::{PackageManager, detect_package_manager, process::hidden_command};
use serde_json::Value;
use std::path::Path;

pub fn query(root: &Path, package: &str, version: &str, cargo: bool) -> Result<String, String> {
    if version.trim().is_empty() {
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
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let tree = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if tree.is_empty() {
            return Err(format!(
                "No dependency path was found for {package}@{version}. {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        return Ok(tree);
    }
    let manager = detect_package_manager(root)
        .map_err(|error| error.to_string())?
        .ok_or("No supported package manager was detected.")?;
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
