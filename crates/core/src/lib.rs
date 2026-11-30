pub mod dependency;
pub mod git;
pub mod project;
pub mod vulnerability;
pub use dependency::{Dependency, DependencyKind, Ecosystem, UpdateKind, classify_update};
pub use project::{DetectedProject, ProjectScanner, ScanOptions};
pub use vulnerability::{Severity, Vulnerability};
