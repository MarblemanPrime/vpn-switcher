use std::env;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const MAX_CAPTURE_BYTES: u64 = 1024 * 1024;
const PIPE_DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Sanitizes untrusted external command/helper output for display and desktop notifications:
/// strips ANSI CSI escape sequences, collapses control/whitespace characters, and truncates
/// to `max_chars` Unicode scalar values.
pub fn sanitize_output_snippet(raw: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(max_chars.saturating_mul(2)));
    let mut chars = raw.chars().peekable();
    let mut last_was_space = false;

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for seq_ch in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&seq_ch) {
                        break;
                    }
                }
            }
            continue;
        }
        if ch.is_control() || ch.is_whitespace() {
            if !cleaned.is_empty() && !last_was_space {
                cleaned.push(' ');
                last_was_space = true;
            }
            continue;
        }
        cleaned.push(ch);
        last_was_space = false;
    }

    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}

pub fn run_with_timeout(
    cmd: &mut Command,
    stdin_data: Option<&[u8]>,
    timeout: Duration,
) -> Result<Output, String> {
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn process: {e}"))?;

    if let Some(bytes) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        let owned = bytes.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&owned);
            let _ = stdin.flush();
        });
    }

    let stdout_rx = child.stdout.take().map(|out| {
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(MAX_CAPTURE_BYTES).read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        rx
    });

    let stderr_rx = child.stderr.take().map(|err| {
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.take(MAX_CAPTURE_BYTES).read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        rx
    });

    let deadline = Instant::now() + timeout;
    let mut poll_delay = Duration::from_millis(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "Process timed out after {:.1}s",
                        timeout.as_secs_f32()
                    ));
                }
                let remaining = deadline.saturating_duration_since(now);
                thread::sleep(poll_delay.min(remaining));
                poll_delay = (poll_delay * 2).min(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Failed waiting for process: {e}"));
            }
        }
    };

    let stdout = stdout_rx
        .and_then(|rx| rx.recv_timeout(PIPE_DRAIN_GRACE).ok())
        .unwrap_or_default();
    let stderr = stderr_rx
        .and_then(|rx| rx.recv_timeout(PIPE_DRAIN_GRACE).ok())
        .unwrap_or_default();

    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub fn command_exists_in_path(bin: &str) -> bool {
    if bin.is_empty() {
        return false;
    }
    if bin.contains('/') {
        return is_executable_file(Path::new(bin));
    }
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path_var).any(|dir| is_executable_file(&dir.join(bin)))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}
