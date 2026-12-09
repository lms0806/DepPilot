use deppilot_core::{Severity, Vulnerability, process::hidden_command};
use serde_json::Value;
use std::{io::Error as IoError, path::Path, process::Output};
use thiserror::Error;

use crate::osv::classify_severity;

#[derive(Debug)]
pub struct AuditFinding {
    pub current_version: Option<String>,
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
    #[error("audit 응답 형식 오류: {0}")]
    InvalidResponse(String),
}

fn command_result(
    output: &Output,
    parse: fn(&Value) -> Result<Vec<AuditFinding>, AuditError>,
) -> Result<Vec<AuditFinding>, AuditError> {
    let parsed = serde_json::from_slice(&output.stdout)
        .map_err(AuditError::from)
        .and_then(|value| parse(&value));
    if output.status.success() {
        return parsed;
    }
    // Audit tools also exit unsuccessfully when a valid report contains findings.
    // An empty report or an error payload must never turn a failed command into success.
    match parsed {
        Ok(findings) if output.status.code().is_some() && !findings.is_empty() => Ok(findings),
        result => {
            let detail = match result {
                Err(error) => error.to_string(),
                Ok(_) => "실패한 명령이 취약점 또는 경고를 보고하지 않았습니다".into(),
            };
            Err(AuditError::Command(format!(
                "종료 상태 {}: {detail}; {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )))
        }
    }
}

fn validate_report(value: &Value) -> Result<(), AuditError> {
    if !value.is_object() {
        return Err(AuditError::InvalidResponse("객체 응답이 필요합니다".into()));
    }
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        return Err(AuditError::Command(error.to_string()));
    }
    Ok(())
}

pub fn npm(project_path: &Path, manager: &str) -> Result<Vec<AuditFinding>, AuditError> {
    let executable = if cfg!(windows) {
        format!("{manager}.cmd")
    } else {
        manager.to_owned()
    };
    let mut command = hidden_command(executable);
    command.current_dir(project_path).args(["audit", "--json"]);
    command_result(&command.output()?, parse_npm)
}

pub fn cargo(project_path: &Path) -> Result<Vec<AuditFinding>, AuditError> {
    let mut command = hidden_command("cargo");
    command.current_dir(project_path).args(["audit", "--json"]);
    command_result(&command.output()?, parse_cargo)
}

pub fn parse_npm(value: &Value) -> Result<Vec<AuditFinding>, AuditError> {
    validate_report(value)?;
    if let Some(advisories) = value.get("advisories") {
        return parse_advisories(advisories);
    }
    let vulnerabilities = value
        .get("vulnerabilities")
        .and_then(Value::as_object)
        .ok_or_else(|| AuditError::InvalidResponse("vulnerabilities 객체가 필요합니다".into()))?;
    let mut findings = Vec::new();
    for (package_name, entry) in vulnerabilities {
        if !entry.is_object()
            || entry.get("severity").and_then(Value::as_str).is_none()
            || entry.get("via").is_none_or(|via| {
                via.as_array().is_none_or(|items| {
                    items
                        .iter()
                        .any(|item| !item.is_object() && !item.is_string())
                })
            })
        {
            return Err(AuditError::InvalidResponse(format!(
                "{package_name}: 잘못된 취약점 항목"
            )));
        }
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
                    current_version: None,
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
                current_version: None,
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

fn parse_advisories(value: &Value) -> Result<Vec<AuditFinding>, AuditError> {
    let advisories = value
        .as_object()
        .ok_or_else(|| AuditError::InvalidResponse("advisories 객체가 필요합니다".into()))?;
    advisories
        .iter()
        .map(|(id, advisory)| {
            let required = |key| {
                advisory.get(key).and_then(Value::as_str).ok_or_else(|| {
                    AuditError::InvalidResponse(format!("advisory {id}: {key} 문자열이 필요합니다"))
                })
            };
            let package_name = required("module_name")?.to_owned();
            let severity = classify_severity(required("severity")?);
            let url = advisory
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let advisory_id = advisory
                .get("github_advisory_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("npm-{id}"));
            let fixed_versions = advisory
                .get("patched_versions")
                .and_then(Value::as_str)
                .filter(|version| !version.is_empty() && *version != "<0.0.0")
                .map(str::to_owned)
                .into_iter()
                .collect();
            let mut versions = advisory
                .get("findings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|finding| finding.get("version").and_then(Value::as_str))
                .collect::<Vec<_>>();
            versions.sort_unstable();
            versions.dedup();
            Ok(AuditFinding {
                current_version: (!versions.is_empty()).then(|| versions.join(", ")),
                package_name,
                vulnerability: Vulnerability {
                    id: advisory_id,
                    aliases: advisory
                        .get("cves")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                    summary: advisory
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    severity,
                    advisory_url: url,
                    fixed_versions,
                    details: advisory
                        .get("overview")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    affected_versions: advisory
                        .get("vulnerable_versions")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .into_iter()
                        .collect(),
                },
            })
        })
        .collect()
}

pub fn parse_cargo(value: &Value) -> Result<Vec<AuditFinding>, AuditError> {
    validate_report(value)?;
    let vulnerability_entries = value
        .pointer("/vulnerabilities/list")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AuditError::InvalidResponse("vulnerabilities.list 배열이 필요합니다".into())
        })?;
    let mut findings = vulnerability_entries
        .iter()
        .map(|entry| cargo_finding(entry, None))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(warnings) = value.get("warnings") {
        let warnings = warnings
            .as_object()
            .ok_or_else(|| AuditError::InvalidResponse("warnings 객체가 필요합니다".into()))?;
        for (kind, entries) in warnings {
            let entries = entries.as_array().ok_or_else(|| {
                AuditError::InvalidResponse(format!("warnings.{kind} 배열이 필요합니다"))
            })?;
            findings.extend(
                entries
                    .iter()
                    .map(|entry| cargo_finding(entry, Some(kind)))
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
    }
    Ok(findings)
}

fn cargo_finding(entry: &Value, warning_kind: Option<&str>) -> Result<AuditFinding, AuditError> {
    let invalid = || {
        AuditError::InvalidResponse(
            "Cargo 취약점의 advisory.id 또는 package.name이 없습니다".into(),
        )
    };
    let advisory = entry.get("advisory").ok_or_else(invalid)?;
    let id = advisory
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(invalid)?;
    let package_name = entry
        .pointer("/package/name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(invalid)?
        .to_owned();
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
    Ok(AuditFinding {
        current_version: entry
            .pointer("/package/version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        package_name,
        vulnerability: Vulnerability {
            id: id.to_owned(),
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

#[cfg(test)]
#[path = "../tests/unit/audit_test.rs"]
mod tests;
