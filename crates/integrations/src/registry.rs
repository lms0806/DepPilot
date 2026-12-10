use async_trait::async_trait;
use deppilot_core::Ecosystem;
use reqwest::{
    Client, Error as ReqwestError, blocking::Client as BlockingClient,
    header::USER_AGENT as USER_AGENT_HEADER,
};
use std::{sync::OnceLock, time::Duration};
use thiserror::Error;

const USER_AGENT: &str = "DepPilot/0.1.0 (desktop dependency manager)";

fn blocking_client() -> &'static BlockingClient {
    static CLIENT: OnceLock<BlockingClient> = OnceLock::new();
    CLIENT.get_or_init(BlockingClient::new)
}

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error(transparent)]
    Http(#[from] ReqwestError),
    #[error("패키지를 찾을 수 없습니다")]
    NotFound,
}
#[async_trait]
pub trait Registry {
    async fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, RegistryError>;
}
pub struct HttpRegistry {
    client: Client,
}
impl Default for HttpRegistry {
    fn default() -> Self {
        Self {
            client: Client::new(),
        }
    }
}
#[async_trait]
impl Registry for HttpRegistry {
    async fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, RegistryError> {
        let url = match ecosystem {
            Ecosystem::Npm => format!("https://registry.npmjs.org/{package}/latest"),
            Ecosystem::Cargo => format!("https://crates.io/api/v1/crates/{package}"),
        };
        let v: serde_json::Value = self
            .client
            .get(url)
            .header(USER_AGENT_HEADER, USER_AGENT)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        v.pointer(if ecosystem == Ecosystem::Npm {
            "/version"
        } else {
            "/crate/max_stable_version"
        })
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or(RegistryError::NotFound)
    }
}

impl HttpRegistry {
    /// Fetch the complete package document, including versions outside the latest release line.
    pub fn versions_blocking(
        ecosystem: Ecosystem,
        package: &str,
    ) -> Result<Vec<String>, RegistryError> {
        let package = package.replace('/', "%2F");
        let url = match ecosystem {
            Ecosystem::Npm => format!("https://registry.npmjs.org/{package}"),
            Ecosystem::Cargo => format!("https://crates.io/api/v1/crates/{package}"),
        };
        versions_blocking_at(blocking_client(), ecosystem, &url)
    }

    pub fn latest_blocking(ecosystem: Ecosystem, package: &str) -> Result<String, RegistryError> {
        let url = match ecosystem {
            Ecosystem::Npm => format!("https://registry.npmjs.org/{package}/latest"),
            Ecosystem::Cargo => format!("https://crates.io/api/v1/crates/{package}"),
        };
        latest_blocking_at(blocking_client(), ecosystem, &url)
    }
}

fn versions_blocking_at(
    client: &BlockingClient,
    ecosystem: Ecosystem,
    url: &str,
) -> Result<Vec<String>, RegistryError> {
    let value: serde_json::Value = client
        .get(url)
        .header(USER_AGENT_HEADER, USER_AGENT)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(30))
        .send()?
        .error_for_status()?
        .json()?;
    let versions = value.get("versions").ok_or(RegistryError::NotFound)?;
    match ecosystem {
        Ecosystem::Npm => Ok(versions
            .as_object()
            .ok_or(RegistryError::NotFound)?
            .iter()
            .filter(|(_, metadata)| {
                metadata.is_object()
                    && metadata
                        .get("deprecated")
                        .is_none_or(|value| value.as_str().is_some_and(str::is_empty))
            })
            .map(|(version, _)| version.clone())
            .collect()),
        Ecosystem::Cargo => Ok(versions
            .as_array()
            .ok_or(RegistryError::NotFound)?
            .iter()
            .filter(|metadata| {
                metadata.get("yanked").and_then(serde_json::Value::as_bool) == Some(false)
            })
            .filter_map(|metadata| {
                metadata
                    .get("num")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .collect()),
    }
}

fn latest_blocking_at(
    client: &BlockingClient,
    ecosystem: Ecosystem,
    url: &str,
) -> Result<String, RegistryError> {
    let value: serde_json::Value = client
        .get(url)
        .header(USER_AGENT_HEADER, USER_AGENT)
        .send()?
        .error_for_status()?
        .json()?;
    value
        .pointer(if ecosystem == Ecosystem::Npm {
            "/version"
        } else {
            "/crate/max_stable_version"
        })
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or(RegistryError::NotFound)
}

#[cfg(test)]
#[path = "../tests/unit/registry_test.rs"]
mod tests;
