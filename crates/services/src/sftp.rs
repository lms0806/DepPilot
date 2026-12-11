//! SFTP v3 client over the user's OpenSSH transport (keys, agent and known_hosts).
use crate::ssh;
use deppilot_storage::config::SshProject;
use std::{
    io::{Read, Write},
    process::{Child, Stdio},
};

pub struct Entry {
    pub name: String,
    pub directory: bool,
    pub file: bool,
}
pub struct Sftp {
    child: Option<Child>,
    input: Box<dyn Write + Send>,
    output: Box<dyn Read + Send>,
    id: u32,
}

struct Packet {
    data: Vec<u8>,
    position: usize,
}
impl Packet {
    fn take(&mut self, length: usize) -> Result<&[u8], String> {
        let end = self
            .position
            .checked_add(length)
            .ok_or("SFTP packet overflow")?;
        let bytes = self
            .data
            .get(self.position..end)
            .ok_or("Truncated SFTP packet")?;
        self.position = end;
        Ok(bytes)
    }
    fn number(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| "Invalid SFTP integer")?,
        ))
    }
    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let length = usize::try_from(self.number()?).map_err(|_| "SFTP field too large")?;
        Ok(self.take(length)?.to_vec())
    }
    fn text(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?).map_err(|e| e.to_string())
    }
    fn attributes(&mut self) -> Result<u32, String> {
        let flags = self.number()?;
        if flags & 1 != 0 {
            self.take(8)?;
        }
        if flags & 2 != 0 {
            self.take(8)?;
        }
        let mode = if flags & 4 != 0 { self.number()? } else { 0 };
        if flags & 8 != 0 {
            self.take(8)?;
        }
        if flags & 0x8000_0000 != 0 {
            let count = self.number()?;
            if count > 1024 {
                return Err("Too many SFTP attributes".into());
            }
            for _ in 0..count {
                self.bytes()?;
                self.bytes()?;
            }
        }
        Ok(mode)
    }
}
fn string(bytes: &[u8], output: &mut Vec<u8>) -> Result<(), String> {
    output.extend(
        u32::try_from(bytes.len())
            .map_err(|_| "SFTP field too large")?
            .to_be_bytes(),
    );
    output.extend(bytes);
    Ok(())
}
impl Sftp {
    pub fn connect(source: &SshProject) -> Result<Self, String> {
        let mut child = ssh::transport(source, true)?
            .arg("sftp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start OpenSSH SFTP: {e}"))?;
        let input = child.stdin.take().ok_or("Missing SFTP input")?;
        let output = child.stdout.take().ok_or("Missing SFTP output")?;
        let mut client = Self {
            child: Some(child),
            input: Box::new(input),
            output: Box::new(output),
            id: 0,
        };
        client.send(&[1, 0, 0, 0, 3])?;
        let mut reply = client.receive()?;
        if reply.take(1)? != [2] || reply.number()? != 3 {
            return Err("Server must support SFTP version 3".into());
        }
        Ok(client)
    }
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        let length = u32::try_from(bytes.len()).map_err(|_| "SFTP request too large")?;
        self.input
            .write_all(&length.to_be_bytes())
            .and_then(|()| self.input.write_all(bytes))
            .and_then(|()| self.input.flush())
            .map_err(|e| e.to_string())
    }
    fn receive(&mut self) -> Result<Packet, String> {
        let mut length = [0; 4];
        self.output.read_exact(&mut length).map_err(|e| {
            format!("SFTP connection failed (check SSH authentication and SFTP support): {e}")
        })?;
        let length =
            usize::try_from(u32::from_be_bytes(length)).map_err(|_| "SFTP packet too large")?;
        if length > 1_048_576 {
            return Err("SFTP packet too large".into());
        }
        let mut data = vec![0; length];
        self.output
            .read_exact(&mut data)
            .map_err(|e| e.to_string())?;
        Ok(Packet { data, position: 0 })
    }
    fn request(&mut self, kind: u8, body: &[u8]) -> Result<(u8, Packet), String> {
        self.id = self.id.wrapping_add(1);
        let mut bytes = vec![kind];
        bytes.extend(self.id.to_be_bytes());
        bytes.extend(body);
        self.send(&bytes)?;
        let mut reply = self.receive()?;
        let kind = *reply.take(1)?.first().ok_or("Missing SFTP type")?;
        if reply.number()? != self.id {
            return Err("SFTP response ID mismatch".into());
        }
        Ok((kind, reply))
    }
    fn status(mut reply: Packet) -> Result<u32, String> {
        let code = reply.number()?;
        if code <= 2 {
            return Ok(code);
        }
        Err(format!("SFTP error {code}: {}", reply.text()?))
    }
    fn path(path: &str) -> Result<Vec<u8>, String> {
        let mut body = Vec::new();
        string(path.as_bytes(), &mut body)?;
        Ok(body)
    }
    pub fn realpath(&mut self, path: &str) -> Result<String, String> {
        let (kind, mut reply) = self.request(16, &Self::path(path)?)?;
        if kind == 101 {
            Self::status(reply)?;
            return Err("Remote path does not exist".into());
        }
        if kind != 104 || reply.number()? != 1 {
            return Err("Invalid SFTP realpath response".into());
        }
        reply.text()
    }
    fn handle(&mut self, kind: u8, body: &[u8]) -> Result<Vec<u8>, String> {
        let (kind, mut reply) = self.request(kind, body)?;
        if kind == 101 {
            Self::status(reply)?;
            return Err("Remote file or directory does not exist".into());
        }
        if kind != 102 {
            return Err("Invalid SFTP handle".into());
        }
        reply.bytes()
    }
    fn close(&mut self, handle: &[u8]) -> Result<(), String> {
        let mut body = Vec::new();
        string(handle, &mut body)?;
        let (kind, reply) = self.request(4, &body)?;
        if kind != 101 || Self::status(reply)? != 0 {
            return Err("SFTP close failed".into());
        }
        Ok(())
    }
    pub fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        let handle = self.handle(11, &Self::path(path)?)?;
        let result: Result<Vec<Entry>, String> = (|| {
            let mut entries = Vec::new();
            loop {
                let mut body = Vec::new();
                string(&handle, &mut body)?;
                let (kind, mut reply) = self.request(12, &body)?;
                if kind == 101 {
                    if Self::status(reply)? == 1 {
                        break;
                    }
                    return Err("SFTP directory read failed".into());
                }
                if kind != 104 {
                    return Err("Invalid SFTP directory response".into());
                }
                let count = reply.number()?;
                if count > 4096 {
                    return Err("Too many directory entries".into());
                }
                for _ in 0..count {
                    let name = reply.text()?;
                    reply.bytes()?;
                    let mode = reply.attributes()?;
                    if name == "." || name == ".." {
                        continue;
                    }
                    if name.is_empty() || name.contains(['/', '\0', '\r', '\n']) {
                        return Err("Unsupported remote filename".into());
                    }
                    entries.push(Entry {
                        name,
                        directory: mode & 0o170000 == 0o040000,
                        file: mode & 0o170000 == 0o100000,
                    });
                    if entries.len() > 10000 {
                        return Err("Too many directory entries".into());
                    }
                }
            }
            Ok(entries)
        })();
        let closed = self.close(&handle);
        let entries = result?;
        closed?;
        Ok(entries)
    }
    pub fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let mut body = Self::path(path)?;
        body.extend(1u32.to_be_bytes());
        body.extend(0u32.to_be_bytes());
        let handle = self.handle(3, &body)?;
        let result: Result<Vec<u8>, String> = (|| {
            let mut bytes = Vec::new();
            loop {
                let mut body = Vec::new();
                string(&handle, &mut body)?;
                body.extend(
                    u64::try_from(bytes.len())
                        .map_err(|_| "File too large")?
                        .to_be_bytes(),
                );
                body.extend(32768u32.to_be_bytes());
                let (kind, mut reply) = self.request(5, &body)?;
                if kind == 101 {
                    if Self::status(reply)? == 1 {
                        break;
                    }
                    return Err("SFTP read failed".into());
                }
                if kind != 103 {
                    return Err("Invalid SFTP data".into());
                }
                let chunk = reply.bytes()?;
                if chunk.is_empty() {
                    return Err("Empty SFTP data packet".into());
                }
                bytes.extend(chunk);
                if bytes.len() > limit {
                    return Err("Remote file size limit exceeded".into());
                }
            }
            Ok(bytes)
        })();
        let closed = self.close(&handle);
        let bytes = result?;
        closed?;
        Ok(bytes)
    }
    pub fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let mut body = Self::path(path)?;
        body.extend(26u32.to_be_bytes());
        body.extend(0u32.to_be_bytes());
        let handle = self.handle(3, &body)?;
        let result: Result<(), String> = (|| {
            let mut offset = 0u64;
            for chunk in bytes.chunks(32768) {
                let mut body = Vec::new();
                string(&handle, &mut body)?;
                body.extend(offset.to_be_bytes());
                string(chunk, &mut body)?;
                let (kind, reply) = self.request(6, &body)?;
                if kind != 101 || Self::status(reply)? != 0 {
                    return Err("SFTP write failed".into());
                }
                offset = offset
                    .checked_add(u64::try_from(chunk.len()).map_err(|_| "File too large")?)
                    .ok_or("File too large")?;
            }
            Ok(())
        })();
        let closed = self.close(&handle);
        result?;
        closed
    }
    pub fn remove(&mut self, path: &str) -> Result<(), String> {
        let (kind, reply) = self.request(13, &Self::path(path)?)?;
        if kind != 101 || !matches!(Self::status(reply)?, 0 | 2) {
            return Err("SFTP remove failed".into());
        }
        Ok(())
    }
}
impl Drop for Sftp {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/sftp_test.rs"]
pub(crate) mod tests;
