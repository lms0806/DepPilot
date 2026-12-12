use deppilot_core::process::hidden_command;
use deppilot_core::redaction::redact_tail;
use std::{
    collections::VecDeque,
    io::{Error as IoError, ErrorKind, Read},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
    time::Duration,
};

/// Diagnostic commands with bounded output; callers interpret success/cancellation.
/// Structured reports that require complete JSON use their own capture policy.
pub struct ProcessRunner;

pub struct ProcessResult {
    pub success: bool,
    pub cancelled: bool,
    pub output: String,
}

// Four bytes per displayed Unicode scalar, independently bounded for each pipe.
const OUTPUT_BUFFER_BYTES: usize = 16_000;

#[derive(Default)]
struct OutputTail {
    bytes: VecDeque<u8>,
    truncated: bool,
}

impl OutputTail {
    fn text(&self) -> String {
        let bytes = self.bytes.iter().copied().collect::<Vec<_>>();
        // A byte boundary may cut a valid UTF-8 character. Discard only its
        // remaining continuation bytes; retain lossy decoding for invalid input.
        let start = if self.truncated {
            bytes
                .iter()
                .take_while(|byte| **byte & 0xc0 == 0x80)
                .count()
        } else {
            0
        };
        String::from_utf8_lossy(bytes.get(start..).unwrap_or_default()).into_owned()
    }
}

fn abbreviated_output(stdout: &OutputTail, stderr: &OutputTail) -> String {
    let combined = format!(
        "{}{}",
        redact_tail(&stdout.text(), stdout.truncated),
        redact_tail(&stderr.text(), stderr.truncated)
    );
    let trimmed = combined.trim();
    let character_count = trimmed.chars().count();
    if character_count <= 4_000 && !stdout.truncated && !stderr.truncated {
        trimmed.to_owned()
    } else {
        let tail = trimmed
            .chars()
            .skip(character_count.saturating_sub(4_000))
            .collect::<String>();
        format!("…출력 앞부분 생략…\n{tail}")
    }
}

fn collect_output(mut reader: impl Read) -> OutputTail {
    let mut output = OutputTail {
        bytes: VecDeque::with_capacity(OUTPUT_BUFFER_BYTES),
        truncated: false,
    };
    let mut chunk = [0_u8; 4_096];
    loop {
        let count = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for byte in chunk.iter().take(count) {
            if output.bytes.len() == OUTPUT_BUFFER_BYTES {
                output.bytes.pop_front();
                output.truncated = true;
            }
            output.bytes.push_back(*byte);
        }
    }
    output
}

fn read_output<T: Read + Send + 'static>(reader: T) -> JoinHandle<OutputTail> {
    thread::spawn(move || collect_output(reader))
}

fn terminate_process_tree(child: &mut Child) {
    if cfg!(windows)
        && hidden_command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    {
        return;
    }
    // taskkill can be unavailable or denied; still terminate the direct child.
    let _ = child.kill();
}

impl ProcessRunner {
    /// Drain both pipes with bounded tail buffers while polling cancellation.
    pub fn run(mut command: Command, cancel: &AtomicBool) -> Result<ProcessResult, IoError> {
        if cancel.load(Ordering::Relaxed) {
            return Ok(ProcessResult {
                success: false,
                cancelled: true,
                output: String::new(),
            });
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout_reader = child.stdout.take().map(read_output);
        let stderr_reader = child.stderr.take().map(read_output);
        let mut was_cancelled = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                was_cancelled = true;
                terminate_process_tree(&mut child);
                break;
            }
            if child.try_wait()?.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let status = child.wait()?;
        let stdout = stdout_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let stderr = stderr_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        Ok(ProcessResult {
            success: status.success() && !was_cancelled,
            cancelled: was_cancelled,
            output: abbreviated_output(&stdout, &stderr),
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/validation_output_test.rs"]
mod tests;
