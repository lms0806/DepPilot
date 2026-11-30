use semver::Version;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ecosystem {
    Npm,
    Cargo,
}
impl Ecosystem {
    pub fn osv_name(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Cargo => "crates.io",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyKind {
    Direct,
    Development,
    Transitive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub name: String,
    pub ecosystem: Ecosystem,
    pub requirement: String,
    pub current_version: Option<String>,
    pub kind: DependencyKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateKind {
    Major,
    Minor,
    Patch,
    PreRelease,
    UpToDate,
    Unknown,
}

pub fn classify_update(current: &str, latest: &str) -> UpdateKind {
    let (Ok(current), Ok(latest)) = (Version::parse(current), Version::parse(latest)) else {
        return UpdateKind::Unknown;
    };
    if latest <= current {
        UpdateKind::UpToDate
    } else if !latest.pre.is_empty() {
        UpdateKind::PreRelease
    } else if latest.major != current.major {
        UpdateKind::Major
    } else if latest.minor != current.minor {
        UpdateKind::Minor
    } else {
        UpdateKind::Patch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_updates() {
        assert_eq!(classify_update("1.2.3", "2.0.0"), UpdateKind::Major);
        assert_eq!(classify_update("1.2.3", "1.3.0"), UpdateKind::Minor);
        assert_eq!(classify_update("1.2.3", "1.2.4"), UpdateKind::Patch);
        assert_eq!(classify_update("2.0.0", "1.9.0"), UpdateKind::UpToDate);
    }
}
