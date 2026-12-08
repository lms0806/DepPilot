use deppilot_core::{PackageManagerError, detect_package_manager, process::hidden_command};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{Error as IoError, Read},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationCommand {
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ValidationResult {
    pub label: String,
    pub command: String,
    pub success: bool,
    pub cancelled: bool,
    pub output: String,
}

#[derive(Debug, Error)]
pub enum ValidationError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    PackageManager(#[from] PackageManagerError),
}

#[derive(Deserialize, Default)]
struct PackageManifest {
    #[serde(default)]
    scripts: BTreeMap<String, String>,
}

fn executable(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    }
}

pub fn detect_commands(project_path: &Path) -> Result<Vec<ValidationCommand>, ValidationError> {
    let mut commands = Vec::new();
    let package_json = project_path.join("package.json");
    if package_json.exists() {
        let manifest: PackageManifest = serde_json::from_str(&fs::read_to_string(package_json)?)?;
        let manager = detect_package_manager(project_path)?
            .map(|manager| manager.as_str())
            .unwrap_or("npm");
        for script in ["build", "test", "lint"] {
            if manifest.scripts.contains_key(script) {
                commands.push(ValidationCommand {
                    label: format!("Node {script}"),
                    program: executable(manager),
                    args: vec!["run".into(), script.into()],
                });
            }
        }
    }
    if project_path.join("Cargo.toml").exists() && project_path.join("Cargo.lock").exists() {
        commands.extend([
            ValidationCommand {
                label: "Cargo check".into(),
                program: "cargo".into(),
                args: vec!["check".into(), "--workspace".into(), "--locked".into()],
            },
            ValidationCommand {
                label: "Cargo test".into(),
                program: "cargo".into(),
                args: vec!["test".into(), "--workspace".into(), "--locked".into()],
            },
            ValidationCommand {
                label: "Cargo clippy".into(),
                program: "cargo".into(),
                args: vec![
                    "clippy".into(),
                    "--workspace".into(),
                    "--all-targets".into(),
                    "--locked".into(),
                    "--".into(),
                    "-D".into(),
                    "warnings".into(),
                ],
            },
        ]);
    }
    Ok(commands)
}

fn abbreviated_output(stdout: &[u8], stderr: &[u8]) -> String {
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );
    let trimmed = combined.trim();
    let character_count = trimmed.chars().count();
    if character_count <= 4_000 {
        trimmed.to_owned()
    } else {
        let tail = trimmed
            .chars()
            .skip(character_count.saturating_sub(4_000))
            .collect::<String>();
        format!("…출력 앞부분 생략…\n{tail}")
    }
}

pub fn run(project_path: &Path) -> Result<Vec<ValidationResult>, ValidationError> {
    let cancelled = Arc::new(AtomicBool::new(false));
    detect_commands(project_path)?
        .into_iter()
        .map(|spec| run_command(project_path, &spec, &cancelled))
        .collect()
}

fn read_output<T: Read + Send + 'static>(mut reader: T) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut output = Vec::new();
        let _ = reader.read_to_end(&mut output);
        output
    })
}

fn terminate_process_tree(child: &mut Child) {
    if cfg!(windows)
        && hidden_command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    {
        return;
    }
    // taskkill can be unavailable or denied; still terminate the direct child.
    let _ = child.kill();
}

pub fn run_command(
    project_path: &Path,
    spec: &ValidationCommand,
    cancel: &Arc<AtomicBool>,
) -> Result<ValidationResult, ValidationError> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(ValidationResult {
            label: spec.label.clone(),
            command: format!("{} {}", spec.program, spec.args.join(" ")),
            success: false,
            cancelled: true,
            output: "사용자가 검증 실행을 중단했습니다".into(),
        });
    }
    let mut child = hidden_command(&spec.program)
        .args(&spec.args)
        .current_dir(project_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_reader = child.stdout.take().map(read_output);
    let stderr_reader = child.stderr.take().map(read_output);
    let mut was_cancelled = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            was_cancelled = true;
            terminate_process_tree(&mut child);
            break;
        }
        if child.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let status = child.wait()?;
    let stdout = stdout_reader
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    let stderr = stderr_reader
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    let output = if was_cancelled {
        "사용자가 검증 실행을 중단했습니다".into()
    } else {
        abbreviated_output(&stdout, &stderr)
    };
    Ok(ValidationResult {
        label: spec.label.clone(),
        command: format!("{} {}", spec.program, spec.args.join(" ")),
        success: status.success() && !was_cancelled,
        cancelled: was_cancelled,
        output,
    })
}

#[derive(Debug, Clone)]
pub struct ProjectValidationResult {
    pub project_name: String,
    pub project_path: PathBuf,
    pub commands: Vec<ValidationResult>,
    pub error: Option<String>,
}

impl ProjectValidationResult {
    pub fn succeeded(&self) -> bool {
        self.error.is_none()
            && !self.commands.is_empty()
            && self
                .commands
                .iter()
                .all(|command| command.success && !command.cancelled)
    }
}

pub fn run_project(project_name: String, project_path: PathBuf) -> ProjectValidationResult {
    match run(&project_path) {
        Ok(commands) if commands.is_empty() => ProjectValidationResult {
            project_name,
            project_path,
            commands,
            error: Some("실행 가능한 build/test/lint 명령을 찾지 못했습니다".into()),
        },
        Ok(commands) => ProjectValidationResult {
            project_name,
            project_path,
            commands,
            error: None,
        },
        Err(error) => ProjectValidationResult {
            project_name,
            project_path,
            commands: Vec::new(),
            error: Some(error.to_string()),
        },
    }
}
