pub mod dependency;
pub mod git;
pub mod project;
pub mod vulnerability;
pub use dependency::{
    Dependency, DependencyKind, Ecosystem, UpdateKind, UpdateSummary, classify_update,
    summarize_updates,
};
pub use project::{DetectedProject, ProjectScanner, ScanOptions};
pub use vulnerability::{Severity, Vulnerability};
