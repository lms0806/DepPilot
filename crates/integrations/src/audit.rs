use deppilot_core::{Severity, Vulnerability, process::hidden_command};
use serde_json::Value;
use std::{io::Error as IoError, path::Path, process::Command};
use thiserror::Error;

use crate::osv::classify_severity;

#[derive(Debug)]
pub struct AuditFinding {
    pub package_name: String,
    pub vulnerability: Vulnerability,
}

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("명령 실행 실패: {0}")]
    Io(#[from] IoError),
    #[error("audit 결과 파싱 실패: {0}")]
    Json(#[from] serde_json::Error),
    #[error("audit 명령 실패: {0}")]
    Command(String),
}

fn command_json(mut command: Command) -> Result<Value, AuditError> {
    let output = command.output()?;
    if let Ok(value) = serde_json::from_slice(&output.stdout) {
        return Ok(value);
    }
    let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(AuditError::Command(if message.is_empty() {
        format!("종료 코드 {}", output.status)
    } else {
        message
    }))
}

pub fn npm(project_path: &Path, manager: &str) -> Result<Vec<AuditFinding>, AuditError> {
    let executable = if cfg!(windows) {
        format!("{manager}.cmd")
    } else {
        manager.to_owned()
    };
    let mut command = hidden_command(executable);
    command.current_dir(project_path).args(["audit", "--json"]);
    parse_npm(&command_json(command)?)
}

pub fn cargo(project_path: &Path) -> Result<Vec<AuditFinding>, AuditError> {
    let mut command = hidden_command("cargo");
    command.current_dir(project_path).args(["audit", "--json"]);
    parse_cargo(&command_json(command)?)
}

pub fn parse_npm(value: &Value) -> Result<Vec<AuditFinding>, AuditError> {
    let Some(vulnerabilities) = value.get("vulnerabilities").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut findings = Vec::new();
    for (package_name, entry) in vulnerabilities {
        let fallback_severity = entry
            .get("severity")
            .and_then(Value::as_str)
            .map(classify_severity)
            .unwrap_or(Severity::Unknown);
        let advisories = entry.get("via").and_then(Value::as_array);
        let mut added = false;
        if let Some(advisories) = advisories {
            for advisory in advisories.iter().filter_map(Value::as_object) {
                let id = advisory
                    .get("source")
                    .and_then(Value::as_u64)
                    .map(|source| format!("npm-{source}"))
                    .or_else(|| {
                        advisory
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| format!("npm-audit-{package_name}"));
                let severity = advisory
                    .get("severity")
                    .and_then(Value::as_str)
                    .map(classify_severity)
                    .unwrap_or(fallback_severity);
                findings.push(AuditFinding {
                    package_name: package_name.clone(),
                    vulnerability: Vulnerability {
                        id,
                        aliases: Vec::new(),
                        summary: advisory
                            .get("title")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        severity,
                        advisory_url: advisory
                            .get("url")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        fixed_versions: Vec::new(),
                        details: None,
                        affected_versions: advisory
                            .get("range")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .into_iter()
                            .collect(),
                    },
                });
                added = true;
            }
        }
        if !added {
            findings.push(AuditFinding {
                package_name: package_name.clone(),
                vulnerability: Vulnerability {
                    id: format!("npm-audit-{package_name}"),
                    aliases: Vec::new(),
                    summary: Some(format!(
                        "영향 범위: {}",
                        entry
                            .get("range")
                            .and_then(Value::as_str)
                            .unwrap_or("알 수 없음")
                    )),
                    severity: fallback_severity,
                    advisory_url: None,
                    fixed_versions: Vec::new(),
                    details: None,
                    affected_versions: entry
                        .get("range")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .into_iter()
                        .collect(),
                },
            });
        }
    }
    Ok(findings)
}

pub fn parse_cargo(value: &Value) -> Result<Vec<AuditFinding>, AuditError> {
    let vulnerability_entries = value
        .pointer("/vulnerabilities/list")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut findings = vulnerability_entries
        .iter()
        .filter_map(|entry| cargo_finding(entry, None))
        .collect::<Vec<_>>();
    if let Some(warnings) = value.get("warnings").and_then(Value::as_object) {
        for (kind, entries) in warnings {
            findings.extend(
                entries
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| cargo_finding(entry, Some(kind))),
            );
        }
    }
    Ok(findings)
}

fn cargo_finding(entry: &Value, warning_kind: Option<&str>) -> Option<AuditFinding> {
    let advisory = entry.get("advisory")?;
    let package_name = entry.pointer("/package/name")?.as_str()?.to_owned();
    let severity = advisory
        .get("cvss")
        .and_then(Value::as_str)
        .map(classify_severity)
        .unwrap_or(Severity::Unknown);
    let fixed_versions = entry
        .pointer("/versions/patched")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let title = advisory
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("설명 없음");
    let summary = warning_kind.map_or_else(
        || title.to_owned(),
        |kind| format!("cargo audit 경고 ({kind}): {title}"),
    );
    Some(AuditFinding {
        package_name,
        vulnerability: Vulnerability {
            id: advisory.get("id")?.as_str()?.to_owned(),
            aliases: advisory
                .get("aliases")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            summary: Some(summary),
            severity,
            advisory_url: advisory
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_owned),
            fixed_versions,
            details: advisory
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned),
            affected_versions: Vec::new(),
        },
    })
}
