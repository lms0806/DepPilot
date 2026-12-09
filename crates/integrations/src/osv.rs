use deppilot_core::{Dependency, Severity, Vulnerability};
use reqwest::{Client, Error as ReqwestError, blocking::Client as BlockingClient};
use serde::{Deserialize, Serialize};
use std::{iter::once, sync::OnceLock};
use thiserror::Error;

fn blocking_client() -> &'static BlockingClient {
    static CLIENT: OnceLock<BlockingClient> = OnceLock::new();
    CLIENT.get_or_init(BlockingClient::new)
}
#[derive(Debug, Error)]
pub enum OsvError {
    #[error(transparent)]
    Http(#[from] ReqwestError),
}
pub struct OsvClient {
    client: Client,
}
impl Default for OsvClient {
    fn default() -> Self {
        Self {
            client: Client::new(),
        }
    }
}
#[derive(Serialize)]
struct Query<'a> {
    version: &'a str,
    package: Package<'a>,
}
#[derive(Serialize)]
struct Package<'a> {
    name: &'a str,
    ecosystem: &'a str,
}
#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    vulns: Vec<OsvVuln>,
}
#[derive(Deserialize)]
struct OsvVuln {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    summary: Option<String>,
    details: Option<String>,
    #[serde(default)]
    affected: Vec<serde_json::Value>,
    references: Option<Vec<Reference>>,
    #[serde(default)]
    severity: Vec<OsvSeverity>,
    #[serde(default)]
    database_specific: serde_json::Value,
}
#[derive(Deserialize)]
struct OsvSeverity {
    score: String,
}
#[derive(Deserialize)]
struct Reference {
    url: String,
}

fn named_severity(value: &str) -> Option<Severity> {
    match value.to_ascii_uppercase().as_str() {
        "CRITICAL" => Some(Severity::Critical),
        "HIGH" => Some(Severity::High),
        "MODERATE" | "MEDIUM" => Some(Severity::Medium),
        "LOW" => Some(Severity::Low),
        _ => None,
    }
}

fn round_up_one_decimal(value: f64) -> f64 {
    (value * 10.0).ceil() / 10.0
}

fn cvss_metric<'a>(vector: &'a str, name: &str) -> Option<&'a str> {
    vector
        .split('/')
        .find_map(|metric| metric.split_once(':').filter(|(key, _)| *key == name))
        .map(|(_, value)| value)
}

fn cvss_v3_score(vector: &str) -> Option<f64> {
    if !vector.starts_with("CVSS:3.") {
        return None;
    }
    let scope_changed = cvss_metric(vector, "S")? == "C";
    let av = match cvss_metric(vector, "AV")? {
        "N" => 0.85,
        "A" => 0.62,
        "L" => 0.55,
        "P" => 0.20,
        _ => return None,
    };
    let ac = match cvss_metric(vector, "AC")? {
        "L" => 0.77,
        "H" => 0.44,
        _ => return None,
    };
    let pr = match (scope_changed, cvss_metric(vector, "PR")?) {
        (_, "N") => 0.85,
        (false, "L") => 0.62,
        (false, "H") => 0.27,
        (true, "L") => 0.68,
        (true, "H") => 0.50,
        _ => return None,
    };
    let ui = match cvss_metric(vector, "UI")? {
        "N" => 0.85,
        "R" => 0.62,
        _ => return None,
    };
    let impact_weight = |metric| match metric {
        "H" => Some(0.56),
        "L" => Some(0.22),
        "N" => Some(0.0),
        _ => None,
    };
    let confidentiality = impact_weight(cvss_metric(vector, "C")?)?;
    let integrity = impact_weight(cvss_metric(vector, "I")?)?;
    let availability = impact_weight(cvss_metric(vector, "A")?)?;
    let impact_subscore: f64 =
        1.0 - (1.0 - confidentiality) * (1.0 - integrity) * (1.0 - availability);
    let impact = if scope_changed {
        7.52 * (impact_subscore - 0.029) - 3.25 * (impact_subscore - 0.02).powi(15)
    } else {
        6.42 * impact_subscore
    };
    if impact <= 0.0 {
        return Some(0.0);
    }
    let exploitability = 8.22 * av * ac * pr * ui;
    let base = if scope_changed {
        (1.08_f64 * (impact + exploitability)).min(10.0_f64)
    } else {
        (impact + exploitability).min(10.0_f64)
    };
    Some(round_up_one_decimal(base))
}

fn severity_from_score(score: f64) -> Severity {
    if score >= 9.0 {
        Severity::Critical
    } else if score >= 7.0 {
        Severity::High
    } else if score >= 4.0 {
        Severity::Medium
    } else if score > 0.0 {
        Severity::Low
    } else {
        Severity::Unknown
    }
}

pub fn classify_severity(score: &str) -> Severity {
    named_severity(score)
        .or_else(|| score.parse::<f64>().ok().map(severity_from_score))
        .or_else(|| cvss_v3_score(score).map(severity_from_score))
        .unwrap_or(Severity::Unknown)
}

fn severity_rank(severity: Severity) -> u8 {
    match severity {
        Severity::Critical => 4,
        Severity::High => 3,
        Severity::Medium => 2,
        Severity::Low => 1,
        Severity::Unknown => 0,
    }
}

fn vulnerability_severity(vulnerability: &OsvVuln) -> Severity {
    let database_severity = vulnerability
        .database_specific
        .get("severity")
        .and_then(serde_json::Value::as_str)
        .map(classify_severity)
        .unwrap_or(Severity::Unknown);
    vulnerability
        .severity
        .iter()
        .map(|item| classify_severity(&item.score))
        .chain(once(database_severity))
        .max_by_key(|severity| severity_rank(*severity))
        .unwrap_or(Severity::Unknown)
}

fn into_vulnerability(vulnerability: OsvVuln) -> Vulnerability {
    let severity = vulnerability_severity(&vulnerability);
    let mut fixed_versions = Vec::new();
    let mut affected_versions = Vec::new();
    for affected in &vulnerability.affected {
        if let Some(versions) = affected
            .get("versions")
            .and_then(serde_json::Value::as_array)
        {
            affected_versions.extend(
                versions
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned),
            );
        }
        for range in affected
            .get("ranges")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let mut introduced = "0";
            let mut open_range = false;
            for event in range
                .get("events")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(start) = event.get("introduced").and_then(serde_json::Value::as_str) {
                    introduced = start;
                    open_range = true;
                }
                for (field, operator) in [("fixed", "<"), ("last_affected", "<="), ("limit", "<")] {
                    if let Some(end) = event.get(field).and_then(serde_json::Value::as_str) {
                        affected_versions.push(format!(">= {introduced}, {operator} {end}"));
                        open_range = false;
                        if field == "fixed" {
                            fixed_versions.push(end.to_owned());
                        }
                    }
                }
            }
            if open_range {
                affected_versions.push(format!(">= {introduced} (상한 정보 없음)"));
            }
        }
    }
    fixed_versions.sort();
    fixed_versions.dedup();
    Vulnerability {
        id: vulnerability.id,
        aliases: vulnerability.aliases,
        summary: vulnerability.summary,
        severity,
        advisory_url: vulnerability
            .references
            .and_then(|mut references| references.pop())
            .map(|reference| reference.url),
        fixed_versions,
        details: vulnerability.details,
        affected_versions,
    }
}
impl OsvClient {
    pub async fn query(&self, d: &Dependency) -> Result<Vec<Vulnerability>, OsvError> {
        let Some(version) = d.current_version.as_deref() else {
            return Ok(vec![]);
        };
        let response: Response = self
            .client
            .post("https://api.osv.dev/v1/query")
            .json(&Query {
                version,
                package: Package {
                    name: &d.name,
                    ecosystem: d.ecosystem.osv_name(),
                },
            })
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(response.vulns.into_iter().map(into_vulnerability).collect())
    }
}

pub fn query_blocking(d: &Dependency) -> Result<Vec<Vulnerability>, OsvError> {
    query_blocking_at(blocking_client(), "https://api.osv.dev/v1/query", d)
}

fn query_blocking_at(
    client: &BlockingClient,
    url: &str,
    d: &Dependency,
) -> Result<Vec<Vulnerability>, OsvError> {
    let Some(version) = d.current_version.as_deref() else {
        return Ok(vec![]);
    };
    let response: Response = client
        .post(url)
        .json(&Query {
            version,
            package: Package {
                name: &d.name,
                ecosystem: d.ecosystem.osv_name(),
            },
        })
        .send()?
        .error_for_status()?
        .json()?;
    Ok(response.vulns.into_iter().map(into_vulnerability).collect())
}

#[cfg(test)]
#[path = "../tests/unit/osv_test.rs"]
mod tests;
