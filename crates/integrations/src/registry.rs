use async_trait::async_trait;
use deppilot_core::Ecosystem;
use thiserror::Error;
const USER_AGENT: &str = "DepPilot/0.1.0 (desktop dependency manager)";
#[derive(Debug, Error)]
pub enum RegistryError {
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("패키지를 찾을 수 없습니다")]
    NotFound,
}
#[async_trait]
pub trait Registry {
    async fn latest(&self, ecosystem: Ecosystem, package: &str) -> Result<String, RegistryError>;
}
pub struct HttpRegistry {
    client: reqwest::Client,
}
impl Default for HttpRegistry {
    fn default() -> Self {
        Self {
            client: reqwest::Client::new(),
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
            .header(reqwest::header::USER_AGENT, USER_AGENT)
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
    pub fn latest_blocking(ecosystem: Ecosystem, package: &str) -> Result<String, RegistryError> {
        let url = match ecosystem {
            Ecosystem::Npm => format!("https://registry.npmjs.org/{package}/latest"),
            Ecosystem::Cargo => format!("https://crates.io/api/v1/crates/{package}"),
        };
        let value: serde_json::Value = reqwest::blocking::Client::new()
            .get(url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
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
}
