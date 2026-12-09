use deppilot_core::{Ecosystem, ProjectScanner, ScanOptions};
use std::{fs, path::Path};

fn write_npm_project(path: &Path) {
    fs::create_dir_all(path).expect("create npm project directory");
    fs::write(path.join("package.json"), "{}").expect("write npm package manifest");
}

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

#[test]
fn max_depth_controls_descent_at_the_manifest_boundary() {
    let directory = tempfile::tempdir().unwrap();
    let nested = directory.path().join("nested");
    write_npm_project(&nested);

    let too_shallow = ProjectScanner::new(ScanOptions {
        max_depth: 1,
        ..Default::default()
    });
    let exact_depth = ProjectScanner::new(ScanOptions {
        max_depth: 2,
        ..Default::default()
    });

    assert!(too_shallow.scan(directory.path()).is_empty());
    assert_eq!(
        exact_depth.scan(directory.path())[0].path,
        nested.canonicalize().unwrap()
    );
}

#[test]
fn prunes_every_default_excluded_directory() {
    let directory = tempfile::tempdir().unwrap();
    for excluded in [".git", "node_modules", "target", ".venv", "vendor"] {
        write_npm_project(&directory.path().join(excluded).join("nested"));
    }
    let included = directory.path().join("workspace");
    write_npm_project(&included);

    let projects = ProjectScanner::new(Default::default()).scan(directory.path());

    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].path, included.canonicalize().unwrap());
}

#[test]
fn git_detection_stays_within_the_selected_root() {
    let repository = tempfile::tempdir().unwrap();
    fs::create_dir(repository.path().join(".git")).unwrap();
    let nested = repository.path().join("packages").join("app");
    write_npm_project(&nested);

    let projects = ProjectScanner::new(Default::default()).scan(repository.path());
    assert!(projects[0].has_git);

    let standalone = tempfile::tempdir().unwrap();
    write_npm_project(standalone.path());
    let projects = ProjectScanner::new(Default::default()).scan(standalone.path());
    assert!(!projects[0].has_git);
}

#[test]
fn missing_root_has_no_false_positive_projects() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");

    assert!(
        ProjectScanner::new(Default::default())
            .scan(&missing)
            .is_empty()
    );
}

#[test]
fn reports_missing_root_with_its_path_and_reason() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let report = ProjectScanner::new(Default::default()).scan_with_report(&missing);

    assert!(report.projects.is_empty());
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].path, missing);
    assert!(!report.warnings[0].message.is_empty());
}

#[test]
fn successful_scan_report_contains_projects_without_warnings() {
    let directory = tempfile::tempdir().unwrap();
    write_npm_project(directory.path());
    let report = ProjectScanner::new(Default::default()).scan_with_report(directory.path());

    assert_eq!(report.projects.len(), 1);
    assert_eq!(
        report.projects[0].path,
        directory.path().canonicalize().unwrap()
    );
    assert!(report.warnings.is_empty());
}

#[cfg(unix)]
#[test]
fn does_not_follow_nested_symlinks_by_default() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write_npm_project(outside.path());
    symlink(outside.path(), directory.path().join("linked-project")).unwrap();

    assert!(
        ProjectScanner::new(Default::default())
            .scan(directory.path())
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn supports_non_utf8_project_directories() {
    use std::os::unix::ffi::OsStringExt;

    let directory = tempfile::tempdir().unwrap();
    let project = directory
        .path()
        .join(std::ffi::OsString::from_vec(vec![b'p', 0xff, b'r']));
    write_npm_project(&project);

    let projects = ProjectScanner::new(Default::default()).scan(directory.path());

    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].path, project.canonicalize().unwrap());
}
