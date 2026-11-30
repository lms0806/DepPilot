use deppilot_core::{Dependency, Vulnerability};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use thiserror::Error;

fn blocking_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::blocking::Client::new)
}
#[derive(Debug, Error)]
pub enum OsvError {
    #[error(transparent)]
    Http(#[from] reqwest::Error),
}
pub struct OsvClient {
    client: reqwest::Client,
}
impl Default for OsvClient {
    fn default() -> Self {
        Self {
            client: reqwest::Client::new(),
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
    references: Option<Vec<Reference>>,
}
#[derive(Deserialize)]
struct Reference {
    url: String,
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
        Ok(response
            .vulns
            .into_iter()
            .map(|v| Vulnerability {
                id: v.id,
                aliases: v.aliases,
                summary: v.summary,
                severity: deppilot_core::vulnerability::Severity::Unknown,
                advisory_url: v.references.and_then(|mut r| r.pop()).map(|r| r.url),
                fixed_versions: vec![],
            })
            .collect())
    }
}

pub fn query_blocking(d: &Dependency) -> Result<Vec<Vulnerability>, OsvError> {
    let Some(version) = d.current_version.as_deref() else {
        return Ok(vec![]);
    };
    let response: Response = blocking_client()
        .post("https://api.osv.dev/v1/query")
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
    Ok(response
        .vulns
        .into_iter()
        .map(|v| Vulnerability {
            id: v.id,
            aliases: v.aliases,
            summary: v.summary,
            severity: deppilot_core::vulnerability::Severity::Unknown,
            advisory_url: v.references.and_then(|mut r| r.pop()).map(|r| r.url),
            fixed_versions: vec![],
        })
        .collect())
}
