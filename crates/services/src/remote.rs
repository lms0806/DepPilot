//! Commands run on the SSH host; file operations use SFTP and parsing stays local.
use crate::{sftp::Sftp, ssh};
use deppilot_core::redaction::{redact, redact_arguments, redact_tail};
use deppilot_integrations::validation::ValidationResult;
use deppilot_storage::config::SshProject;
use std::{
    collections::VecDeque,
    io::Read,
    process::{Output, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub fn shell_words(args: &[String]) -> String {
    args.iter()
        .map(|s| ssh::quote(s))
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn output(source: &SshProject, folder: &str, args: &[String]) -> Result<Output, String> {
    ssh::command(
        source,
        &format!(
            "cd {} && env GIT_TERMINAL_PROMPT=0 GCM_INTERACTIVE=Never NO_COLOR=1 {}",
            ssh::quote(folder),
            shell_words(args)
        ),
    )?
    .output()
    .map_err(|e| e.to_string())
}
pub fn text(source: &SshProject, folder: &str, args: &[String]) -> Result<String, String> {
    let out = output(source, folder, args)?;
    if !out.status.success() {
        return Err(redact(String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
pub fn args(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

pub fn manager(client: &mut Sftp, folder: &str) -> Result<String, String> {
    let mut current = folder.to_owned();
    loop {
        let entries = client.list(&current)?;
        if entries.iter().any(|e| e.file && e.name == "package.json") {
            let value: serde_json::Value = serde_json::from_slice(
                &client.read(&ssh::join(&current, "package.json"), 8_388_608)?,
            )
            .map_err(|e| e.to_string())?;
            if let Some(declared) = value
                .get("packageManager")
                .and_then(serde_json::Value::as_str)
            {
                let manager = declared.split('@').next().unwrap_or("");
                if ["npm", "pnpm", "yarn", "bun"].contains(&manager) {
                    return Ok(manager.to_owned());
                }
                return Err("Unsupported remote package manager".into());
            }
        }
        let mut managers = Vec::new();
        for (file, name) in [
            ("pnpm-lock.yaml", "pnpm"),
            ("yarn.lock", "yarn"),
            ("bun.lock", "bun"),
            ("bun.lockb", "bun"),
            ("package-lock.json", "npm"),
            ("npm-shrinkwrap.json", "npm"),
        ] {
            if entries.iter().any(|e| e.file && e.name == file) && !managers.contains(&name) {
                managers.push(name);
            }
        }
        if managers.len() > 1 {
            return Err("Conflicting remote lockfiles".into());
        }
        if let Some(name) = managers.first() {
            return Ok((*name).to_owned());
        }
        if current == "/" {
            return Err("No supported remote package manager was detected".into());
        }
        current = parent(&current);
    }
}
pub fn parent(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit_once('/')
        .map_or("/", |(p, _)| if p.is_empty() { "/" } else { p })
        .to_owned()
}

fn tail(mut reader: impl Read) -> Result<String, String> {
    let mut bytes = VecDeque::new();
    let mut truncated = false;
    let mut chunk = [0; 4096];
    loop {
        let count = reader.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        for byte in chunk.iter().take(count) {
            if bytes.len() >= 16000 {
                bytes.pop_front();
                truncated = true;
            }
            bytes.push_back(*byte);
        }
    }
    Ok(redact_tail(
        &String::from_utf8_lossy(&bytes.into_iter().collect::<Vec<_>>()),
        truncated,
    ))
}

/// Cancellation is acknowledged only after the remote process group has stopped.
pub fn run(
    source: &SshProject,
    folder: &str,
    arguments: &[String],
    label: &str,
    cancel: &AtomicBool,
) -> Result<ValidationResult, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(ValidationResult {
            label: redact(label),
            command: redact(&shell_words(&redact_arguments(arguments))),
            success: false,
            cancelled: true,
            output: String::new(),
        });
    }
    let token = String::from_utf8(ssh::run_remote(
        source,
        "command -v setsid >/dev/null && mktemp -d /tmp/deppilot-command.XXXXXXXXXX",
    )?)
    .map_err(|e| e.to_string())?
    .trim()
    .to_owned();
    if !token
        .strip_prefix("/tmp/deppilot-command.")
        .is_some_and(|suffix| {
            !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_alphanumeric())
        })
    {
        return Err("Invalid remote command directory".into());
    }
    let mut client = Sftp::connect(source)?;
    let script = format!(
        r#"cd {folder} || exit 1
setsid sh -c {command} &
pid=$!
stop() {{ kill -TERM "-$pid" 2>/dev/null; sleep 1; kill -KILL "-$pid" 2>/dev/null; wait "$pid" 2>/dev/null; }}
trap 'stop; exit 125' HUP INT TERM
while kill -0 "$pid" 2>/dev/null; do
 if test -f {marker}; then stop; exit 125; fi
 sleep 0.2
done
wait "$pid"
exit $?
"#,
        folder = ssh::quote(folder),
        command = ssh::quote(&format!(
            "exec env CI=true GIT_TERMINAL_PROMPT=0 GCM_INTERACTIVE=Never NO_COLOR=1 {}",
            shell_words(arguments)
        )),
        marker = ssh::quote(&ssh::join(&token, "cancel"))
    );
    let mut child = ssh::command(source, &format!("sh -c {}", ssh::quote(&script)))?
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("Missing SSH stdout")?;
    let stderr = child.stderr.take().ok_or("Missing SSH stderr")?;
    let out = thread::spawn(move || tail(stdout));
    let err = thread::spawn(move || tail(stderr));
    let started = Instant::now();
    let mut requested = false;
    let status = loop {
        if (cancel.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(1800))
            && !requested
        {
            client
                .write(&ssh::join(&token, "cancel"), b"cancel")
                .map_err(|error| format!("Remote command termination is unconfirmed: {error}"))?;
            requested = true;
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("Remote command termination is unconfirmed: {e}"))?
        {
            break status;
        }
        thread::sleep(Duration::from_millis(100));
    };
    let stdout = out.join().map_err(|_| "SSH output reader failed")??;
    let stderr = err.join().map_err(|_| "SSH error reader failed")??;
    let _ = ssh::run_remote(
        source,
        &format!("rm -f {0}/cancel; rmdir {0}", ssh::quote(&token)),
    );
    if status.code() == Some(255) || status.code().is_none() {
        return Err(format!(
            "SSH disconnected; remote command termination is unconfirmed. Verify remote state before retrying. {stderr}"
        ));
    }
    Ok(ValidationResult {
        label: redact(label),
        command: redact(&shell_words(&redact_arguments(arguments))),
        success: status.success() && !requested,
        cancelled: requested,
        output: format!("{stdout}{stderr}"),
    })
}

#[cfg(test)]
#[path = "../tests/unit/remote_output_test.rs"]
mod tests;
