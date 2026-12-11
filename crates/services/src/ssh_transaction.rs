use crate::{remote, sftp::Sftp, ssh};
use deppilot_storage::config::SshProject;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

/// Byte-for-byte local recovery copies survive a lost connection or failed rollback.
pub struct Transaction {
    files: BTreeMap<String, Option<Vec<u8>>>,
    backup: Option<PathBuf>,
}

#[cfg(test)]
#[path = "../tests/unit/ssh_transaction_test.rs"]
mod tests;
impl Transaction {
    pub fn begin(
        source: &SshProject,
        client: &mut Sftp,
        snapshot: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let root = client.realpath(&source.path)?;
        let repository = remote::text(
            source,
            &root,
            &remote::args(&["git", "rev-parse", "--show-toplevel"]),
        )?;
        if root != repository
            && !root.starts_with(&format!("{}/", repository.trim_end_matches('/')))
        {
            return Err("Remote folder is outside its Git repository".into());
        }
        let mut folders = BTreeSet::new();
        folders.insert(source.path.clone());
        for path in snapshot.keys() {
            folders.insert(remote::parent(&ssh::join(&source.path, path)));
        }
        let mut ancestor = root.clone();
        while ancestor != repository {
            ancestor = remote::parent(&ancestor);
            folders.insert(ancestor.clone());
        }
        let mut files = BTreeMap::new();
        let mut total = 0usize;
        for folder in folders {
            let entries = client.list(&folder)?;
            for name in ssh::FILES.iter().copied().chain(["bun.lockb"]) {
                let path = ssh::join(&folder, name);
                let original = if let Some(entry) = entries.iter().find(|e| e.name == name) {
                    if !entry.file {
                        return Err(format!(
                            "Symlink or non-file metadata is unsupported: {path}"
                        ));
                    }
                    let bytes = client.read(&path, 8_388_608)?;
                    total = total.saturating_add(bytes.len());
                    if total > 67_108_864 {
                        return Err("Remote backup size limit exceeded".into());
                    }
                    Some(bytes)
                } else {
                    None
                };
                files.insert(path, original);
            }
        }
        let mut args = remote::args(&[
            "git",
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--",
        ]);
        args.extend(files.keys().cloned());
        if !remote::text(source, &root, &args)?.is_empty() {
            return Err("Remote manifests or lockfiles have existing Git changes; commit or restore them first".into());
        }
        let directory = tempfile::Builder::new()
            .prefix("deppilot-ssh-backup-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        let mut index = BTreeMap::new();
        for (i, (path, bytes)) in files.iter().enumerate() {
            if let Some(bytes) = bytes {
                fs::write(directory.path().join(i.to_string()), bytes)
                    .map_err(|e| e.to_string())?;
            }
            index.insert(path.clone(), bytes.as_ref().map(|_| i.to_string()));
        }
        fs::write(
            directory.path().join("index.json"),
            serde_json::to_vec_pretty(&index).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            files,
            backup: Some(directory.keep()),
        })
    }
    pub fn finish(&mut self) {
        if let Some(path) = self.backup.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
    pub fn retain(&self) -> String {
        self.backup
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }
    pub fn rollback(&mut self, client: &mut Sftp) -> Result<(), String> {
        let mut errors = Vec::new();
        for (path, bytes) in &self.files {
            let restored = match bytes {
                Some(bytes) => client.write(path, bytes),
                None => client.remove(path),
            };
            if let Err(error) = restored {
                errors.push(format!("{path}: {error}"));
            }
        }
        if !errors.is_empty() {
            return Err(format!(
                "Rollback failed; backups retained at {}\n{}",
                self.retain(),
                errors.join("\n")
            ));
        }
        self.finish();
        Ok(())
    }
}
