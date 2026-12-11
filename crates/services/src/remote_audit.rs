use crate::{remote, sftp::Sftp};
use deppilot_integrations::audit::{self, AuditFinding};
use deppilot_storage::config::SshProject;

pub fn node(source: &SshProject, manager: &str) -> Result<Vec<AuditFinding>, String> {
    let mut args = remote::args(&[manager, "audit", "--json"]);
    let classic = manager == "yarn"
        && remote::text(source, &source.path, &remote::args(&["yarn", "--version"]))?
            .starts_with("1.");
    if manager == "yarn" && !classic {
        args = remote::args(&["yarn", "npm", "audit", "--all", "--recursive", "--json"]);
    }
    let mut output = remote::output(source, &source.path, &args)?;
    if classic {
        output.stdout = serde_json::to_vec(
            &audit::parse_yarn_lines(&output.stdout).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    audit::command_result(&output, audit::parse_node_audit).map_err(|e| e.to_string())
}
pub fn cargo(source: &SshProject) -> Result<Vec<AuditFinding>, String> {
    let output = remote::output(
        source,
        &source.path,
        &remote::args(&["cargo", "audit", "--json"]),
    )?;
    audit::command_result(&output, audit::parse_cargo).map_err(|e| e.to_string())
}
pub fn available(source: &SshProject) -> Result<(Option<String>, bool), String> {
    let mut client = Sftp::connect(source)?;
    let files = client.list(&source.path)?;
    let node = if files.iter().any(|e| e.file && e.name == "package.json") {
        Some(remote::manager(&mut client, &source.path)?)
    } else {
        None
    };
    Ok((node, files.iter().any(|e| e.file && e.name == "Cargo.lock")))
}
