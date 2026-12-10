//! Resolve upgrade policies before approval, without modifying project files.
use crate::models::{DependencyRow, SelectedUpdate};
use deppilot_core::{Dependency, Ecosystem, Vulnerability};
use deppilot_integrations::{osv, registry::HttpRegistry};
use semver::Version;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateTarget {
    #[default]
    Latest,
    Patch,
    Minor,
    Exact,
    Security,
}

pub trait TargetBackend {
    /// Published versions available for installation (excluding yanked/deprecated releases).
    fn versions(&self, ecosystem: Ecosystem, package: &str) -> Result<Vec<String>, String>;
    fn vulnerabilities(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String>;
}

pub struct LiveTargetBackend;
impl TargetBackend for LiveTargetBackend {
    fn versions(&self, ecosystem: Ecosystem, package: &str) -> Result<Vec<String>, String> {
        HttpRegistry::versions_blocking(ecosystem, package).map_err(|error| error.to_string())
    }

    fn vulnerabilities(&self, dependency: &Dependency) -> Result<Vec<Vulnerability>, String> {
        osv::query_blocking(dependency).map_err(|error| error.to_string())
    }
}

pub fn resolve(
    row: &DependencyRow,
    target: UpdateTarget,
    exact: &str,
    backend: &impl TargetBackend,
) -> Result<SelectedUpdate, String> {
    let version = resolve_version(row, target, exact, backend)
        .map_err(|error| format!("{}: {error}", row.dependency.name))?;
    Ok(SelectedUpdate {
        pin_version: target != UpdateTarget::Latest,
        current_version: row.dependency.current_version.clone(),
        name: row.dependency.name.clone(),
        version,
        kind: row.dependency.kind,
        ecosystem: row.dependency.ecosystem,
        manifest_path: row.manifest_path.clone(),
        cargo_workspace: row.cargo_workspace,
    })
}

fn resolve_version(
    row: &DependencyRow,
    target: UpdateTarget,
    exact: &str,
    backend: &impl TargetBackend,
) -> Result<String, String> {
    if target == UpdateTarget::Latest {
        return row
            .latest
            .clone()
            .ok_or_else(|| "먼저 최신 버전 + OSV 검사를 실행하세요".into());
    }
    let current = row
        .dependency
        .current_version
        .as_deref()
        .ok_or("현재 설치 버전을 확인할 수 없습니다. 다시 Scan하세요")?
        .parse::<Version>()
        .map_err(|_| "현재 설치 버전이 올바르지 않습니다")?;
    let exact = if target == UpdateTarget::Exact {
        Some(
            exact
                .trim()
                .parse::<Version>()
                .map_err(|_| "지정 버전은 1.2.3 형식이어야 합니다")?,
        )
    } else {
        None
    };
    if exact.as_ref().is_some_and(|version| version <= &current) {
        return Err("지정 버전은 현재 설치 버전보다 높아야 합니다".into());
    }
    let mut versions = backend
        .versions(row.dependency.ecosystem, &row.dependency.name)?
        .into_iter()
        .filter_map(|value| value.parse::<Version>().ok())
        .filter(|version| version > &current)
        .filter(|version| target == UpdateTarget::Exact || version.pre.is_empty())
        .collect::<Vec<_>>();
    versions.sort();
    versions.dedup();
    let selected = match target {
        UpdateTarget::Patch => versions
            .into_iter()
            .rev()
            .find(|version| version.major == current.major && version.minor == current.minor),
        UpdateTarget::Minor => versions
            .into_iter()
            .rev()
            .find(|version| version.major == current.major),
        UpdateTarget::Exact => versions
            .into_iter()
            .find(|version| Some(version) == exact.as_ref()),
        UpdateTarget::Security => return security_version(&row.dependency, &versions, backend),
        UpdateTarget::Latest => None,
    };
    selected
        .map(|version| version.to_string())
        .ok_or_else(|| "조건에 맞는 공개 버전이 없습니다 (철회·사용 중단 버전 제외)".into())
}

fn security_version(
    dependency: &Dependency,
    published: &[Version],
    backend: &impl TargetBackend,
) -> Result<String, String> {
    let vulnerabilities = backend.vulnerabilities(dependency)?;
    if vulnerabilities.is_empty() {
        return Err("현재 버전에서 OSV 취약점이 발견되지 않았습니다".into());
    }
    let mut fixes = vulnerabilities
        .iter()
        .flat_map(|vulnerability| &vulnerability.fixed_versions)
        .filter_map(|value| value.parse::<Version>().ok())
        .filter(|version| published.contains(version))
        .collect::<Vec<_>>();
    fixes.sort();
    fixes.dedup();
    for version in fixes {
        let mut candidate = dependency.clone();
        candidate.current_version = Some(version.to_string());
        // Re-query every candidate: a fix for one advisory can still affect another.
        if backend.vulnerabilities(&candidate)?.is_empty() {
            return Ok(version.to_string());
        }
    }
    Err("공개된 안정 수정 버전 중 OSV 취약점이 없는 후보를 찾지 못했습니다".into())
}
