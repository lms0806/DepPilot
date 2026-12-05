pub use deppilot_integrations::validation::ProjectValidationResult;
use deppilot_integrations::validation::{self, ValidationCommand, ValidationResult};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub trait ValidationBackend {
    fn detect(&self, path: &Path) -> Result<Vec<ValidationCommand>, String>;
    fn execute(
        &self,
        path: &Path,
        command: &ValidationCommand,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ValidationResult, String>;
}
pub struct LiveValidationBackend;
impl ValidationBackend for LiveValidationBackend {
    fn detect(&self, path: &Path) -> Result<Vec<ValidationCommand>, String> {
        validation::detect_commands(path).map_err(|error| error.to_string())
    }
    fn execute(
        &self,
        path: &Path,
        command: &ValidationCommand,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ValidationResult, String> {
        validation::run_command(path, command, cancel).map_err(|error| error.to_string())
    }
}
pub struct ValidationRunner;
impl ValidationRunner {
    pub fn run(
        name: &str,
        path: &Path,
        cancel: &Arc<AtomicBool>,
        fail_fast: bool,
        progress: impl FnMut(&str),
    ) -> ProjectValidationResult {
        Self::run_with(
            name,
            path,
            cancel,
            fail_fast,
            progress,
            &LiveValidationBackend,
        )
    }
    pub fn run_with(
        name: &str,
        path: &Path,
        cancel: &Arc<AtomicBool>,
        fail_fast: bool,
        mut progress: impl FnMut(&str),
        backend: &impl ValidationBackend,
    ) -> ProjectValidationResult {
        let mut result = ProjectValidationResult {
            project_name: name.to_owned(),
            project_path: path.to_owned(),
            commands: Vec::new(),
            error: None,
        };
        if cancel.load(Ordering::Relaxed) {
            result.error = Some("프로젝트 검증을 중단했습니다".into());
            return result;
        }
        let commands = match backend.detect(path) {
            Ok(commands) if !commands.is_empty() => commands,
            Ok(_) => {
                result.error = Some("실행 가능한 build/test/lint 명령을 찾지 못했습니다".into());
                return result;
            }
            Err(error) => {
                result.error = Some(error);
                return result;
            }
        };
        for command in commands {
            if cancel.load(Ordering::Relaxed) {
                result.error = Some("프로젝트 검증을 중단했습니다".into());
                break;
            }
            progress(&command.label);
            if cancel.load(Ordering::Relaxed) {
                result.error = Some("프로젝트 검증을 중단했습니다".into());
                break;
            }
            match backend.execute(path, &command, cancel) {
                Ok(checked) => {
                    let stop = checked.cancelled || (fail_fast && !checked.success);
                    result.commands.push(checked);
                    if stop {
                        break;
                    }
                }
                Err(error) => {
                    result.error = Some(error);
                    break;
                }
            }
        }
        if cancel.load(Ordering::Relaxed) {
            result.error = Some("프로젝트 검증을 중단했습니다".into());
        }
        result
    }
}
