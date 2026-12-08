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

#[test]
fn ignores_cargo_manifest_without_sibling_lockfile() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("src-tauri");
    let member = workspace.join("core");
    fs::create_dir_all(&member).unwrap();
    fs::write(
        workspace.join("Cargo.toml"),
        "[workspace]\nmembers = [\"core\"]\n",
    )
    .unwrap();
    fs::write(workspace.join("Cargo.lock"), "version = 4\n").unwrap();
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    let projects = ProjectScanner::new(Default::default()).scan(directory.path());

    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].path, workspace.canonicalize().unwrap());
}

#[test]
fn returns_projects_and_ecosystems_in_stable_order() {
    let directory = tempfile::tempdir().unwrap();
    let later = directory.path().join("z-project");
    let earlier = directory.path().join("a-project");
    fs::create_dir_all(&later).unwrap();
    fs::create_dir_all(&earlier).unwrap();

    // Create entries in the opposite order to the expected scan result.
    fs::write(later.join("package.json"), "{}").unwrap();
    fs::write(earlier.join("Cargo.lock"), "version = 4\n").unwrap();
    fs::write(earlier.join("Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(earlier.join("package.json"), "{}").unwrap();

    let scanner = ProjectScanner::new(Default::default());
    let first = scanner.scan(directory.path());
    let second = scanner.scan(directory.path());

    assert_eq!(first, second);
    assert_eq!(
        first
            .iter()
            .map(|project| project.path.clone())
            .collect::<Vec<_>>(),
        vec![
            earlier.canonicalize().unwrap(),
            later.canonicalize().unwrap()
        ]
    );
    assert_eq!(first[0].ecosystems, vec![Ecosystem::Npm, Ecosystem::Cargo]);
}
