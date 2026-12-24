//! Read installed direct dependency versions without invoking package managers.
use crate::npm;
use deppilot_core::{Dependency, PackageManager, detect_package_manager};
use semver::Version;
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path};

pub fn apply_versions(root: &Path, dependencies: &mut [Dependency]) -> Result<(), String> {
    let manager = detect_package_manager(root).map_err(|error| error.to_string())?;
    if matches!(manager, None | Some(PackageManager::Pnpm))
        && !root.join("pnpm-lock.yaml").is_file()
    {
        for ancestor in root.ancestors().skip(1) {
            let lock = ancestor.join("pnpm-lock.yaml");
            if ancestor.join("pnpm-workspace.yaml").is_file() && lock.is_file() {
                let importer = root
                    .strip_prefix(ancestor)
                    .map_err(|error| error.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                return npm::apply_pnpm_importer_versions(&lock, &importer, dependencies)
                    .map_err(|error| format!("pnpm-lock.yaml ({importer}): {error}"));
            }
            // Do not inherit a workspace across another project's package boundary.
            if ancestor.join("package.json").is_file() {
                break;
            }
        }
    }
    match manager {
        Some(PackageManager::Npm) => {
            let name = if root.join("npm-shrinkwrap.json").exists() {
                "npm-shrinkwrap.json"
            } else {
                "package-lock.json"
            };
            npm::apply_lock_versions(&root.join(name), dependencies)
                .map_err(|error| format!("{name}: {error}"))
        }
        Some(PackageManager::Pnpm) => {
            npm::apply_pnpm_lock_versions(&root.join("pnpm-lock.yaml"), dependencies)
                .map_err(|error| format!("pnpm-lock.yaml: {error}"))
        }
        Some(PackageManager::Yarn) => read_lock(root, "yarn.lock", dependencies, yarn_versions),
        Some(PackageManager::Bun) => {
            if !root.join("bun.lock").exists() && root.join("bun.lockb").exists() {
                return Err("bun.lockb: 바이너리 lockfile은 지원하지 않습니다. bun install --save-text-lockfile --frozen-lockfile --lockfile-only로 bun.lock을 생성하세요".into());
            }
            read_lock(root, "bun.lock", dependencies, bun_versions)
        }
        None => Ok(()),
    }
}

fn read_lock(
    root: &Path,
    name: &str,
    dependencies: &mut [Dependency],
    parse: impl FnOnce(&str, &[Dependency]) -> Result<Vec<Option<String>>, String>,
) -> Result<(), String> {
    let path = root.join(name);
    if !path.exists() {
        return Ok(());
    }
    let result = fs::read_to_string(path)
        .map_err(|error| error.to_string())
        .and_then(|source| parse(&source, dependencies))
        .map_err(|error| format!("{name}: {error}"))?;
    // Parse completely before touching any rows.
    for (dependency, version) in dependencies.iter_mut().zip(result) {
        dependency.current_version = version;
    }
    Ok(())
}

#[derive(Deserialize)]
struct YarnEntry {
    version: Option<String>,
}

fn yarn_versions(source: &str, dependencies: &[Dependency]) -> Result<Vec<Option<String>>, String> {
    let entries = if source.lines().any(|line| line.starts_with("__metadata:")) {
        let mut entries: BTreeMap<String, yaml_serde::Value> =
            yaml_serde::from_str(source).map_err(|error| error.to_string())?;
        entries.remove("__metadata");
        entries
            .into_iter()
            .map(|(key, value)| {
                let entry: YarnEntry =
                    yaml_serde::from_value(value).map_err(|error| error.to_string())?;
                Ok((key, entry.version))
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        classic_entries(source)?
    };
    Ok(dependencies
        .iter()
        .map(|dependency| {
            let classic = format!("{}@{}", dependency.name, dependency.requirement);
            let berry = format!("{}@npm:{}", dependency.name, dependency.requirement);
            entries.iter().find_map(|(selectors, version)| {
                selectors
                    .split(',')
                    .map(|selector| selector.trim().trim_matches('"'))
                    .any(|selector| selector == classic || selector == berry)
                    .then(|| {
                        version
                            .as_deref()
                            .filter(|version| Version::parse(version).is_ok())
                            .map(str::to_owned)
                    })
                    .flatten()
            })
        })
        .collect())
}

type YarnEntries = Vec<(String, Option<String>)>;

fn classic_entries(source: &str) -> Result<YarnEntries, String> {
    let mut entries = Vec::new();
    let mut current = None;
    for line in source.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            let header = line.strip_suffix(':').ok_or("잘못된 Yarn lock 항목")?;
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some((header.to_owned(), None));
        } else if let Some(value) = line.strip_prefix("  version ") {
            let value: String = serde_json::from_str(value).map_err(|error| error.to_string())?;
            let entry = current
                .as_mut()
                .ok_or("Yarn version에 대응하는 항목이 없습니다")?;
            entry.1 = Some(value);
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    if entries.iter().any(|(_, version)| version.is_none()) {
        return Err("Yarn lock 항목에 version이 없습니다".into());
    }
    Ok(entries)
}

#[derive(Deserialize)]
struct BunLock {
    #[serde(rename = "lockfileVersion")]
    version: u64,
    packages: BTreeMap<String, Vec<serde_json::Value>>,
}

fn bun_versions(source: &str, dependencies: &[Dependency]) -> Result<Vec<Option<String>>, String> {
    let lock: BunLock =
        serde_json::from_str(&normalize_jsonc(source)?).map_err(|error| error.to_string())?;
    if lock.version != 1 && lock.version != 0 {
        return Err(format!(
            "지원하지 않는 Bun lockfileVersion: {}",
            lock.version
        ));
    }
    Ok(dependencies
        .iter()
        .map(|dependency| {
            let locator = lock.packages.get(&dependency.name)?.first()?.as_str()?;
            let (name, version) = locator.rsplit_once('@')?;
            // Aliases, workspace links and Git sources must not be queried as npm versions.
            (name == dependency.name && Version::parse(version).is_ok()).then(|| version.to_owned())
        })
        .collect())
}

/// Bun's JSONC permits comments and trailing commas; never alter string contents.
fn normalize_jsonc(source: &str) -> Result<String, String> {
    let mut chars = source.chars().peekable();
    let mut clean = String::new();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if in_string {
            clean.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
            clean.push(ch);
        } else if ch == '/' && chars.peek() == Some(&'/') {
            for next in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
            clean.push('\n');
        } else if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut closed = false;
            while let Some(next) = chars.next() {
                if next == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    closed = true;
                    break;
                }
            }
            if !closed {
                return Err("종료되지 않은 JSONC 주석".into());
            }
            clean.push(' ');
        } else {
            clean.push(ch);
        }
    }
    Ok(remove_trailing_commas(&clean))
}

fn remove_trailing_commas(clean: &str) -> String {
    let mut chars = clean.chars().peekable();
    let mut result = String::new();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if in_string {
            result.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
            result.push(ch);
        } else if ch == ',' {
            let next = chars.clone().find(|ch| !ch.is_whitespace());
            if !matches!(next, Some('}' | ']')) {
                result.push(ch);
            }
        } else {
            result.push(ch);
        }
    }
    result
}
