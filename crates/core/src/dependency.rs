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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DependencyKind {
    Direct,
    Development,
    Build,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateSummary {
    pub total: usize,
    pub major: usize,
    pub minor: usize,
    pub patch: usize,
    pub pre_release: usize,
}

pub fn summarize_updates(kinds: impl IntoIterator<Item = UpdateKind>) -> UpdateSummary {
    let mut summary = UpdateSummary::default();
    for kind in kinds {
        match kind {
            UpdateKind::Major => summary.major = summary.major.saturating_add(1),
            UpdateKind::Minor => summary.minor = summary.minor.saturating_add(1),
            UpdateKind::Patch => summary.patch = summary.patch.saturating_add(1),
            UpdateKind::PreRelease => {
                summary.pre_release = summary.pre_release.saturating_add(1);
            }
            UpdateKind::UpToDate | UpdateKind::Unknown => continue,
        }
        summary.total = summary.total.saturating_add(1);
    }
    summary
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
