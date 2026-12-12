#![cfg_attr(test, allow(dead_code_pub_in_binary))]

pub mod dependency;
pub mod git;
pub mod package_manager;
pub mod process;
pub mod project;
pub mod redaction;
pub mod vulnerability;
pub use dependency::{
    Dependency, DependencyKind, Ecosystem, UpdateKind, UpdateSummary, classify_update,
    summarize_updates,
};
pub use package_manager::{PackageManager, PackageManagerError, detect_package_manager};
pub use project::{DetectedProject, ProjectScanner, ScanOptions, ScanReport, ScanWarning};
pub use vulnerability::{Severity, Vulnerability};
