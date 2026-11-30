use deppilot_core::{Ecosystem, ProjectScanner};
use std::fs;

#[test]
fn detects_projects_and_ignores_build_directories() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("package.json"), "{}").unwrap();
    fs::create_dir(directory.path().join("target")).unwrap();
    fs::write(directory.path().join("target/Cargo.toml"), "").unwrap();

    let projects = ProjectScanner::new(Default::default()).scan(directory.path());

    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].ecosystems, vec![Ecosystem::Npm]);
}
