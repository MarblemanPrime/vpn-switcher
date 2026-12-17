use serde::{Deserialize, Serialize};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::process::{run_with_timeout, sanitize_output_snippet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WarpState {
    Connected,
    Connecting,
    Disconnected,
    Error,
}

impl WarpState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Connecting => "connecting",
            Self::Disconnected => "disconnected",
            Self::Error => "error",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Connected | Self::Connecting)
    }
}

pub trait WarpBackend: Send + Sync {
    fn get_status(&self) -> WarpState;
    fn connect(&self, timeout: Duration) -> Result<String, String>;
    fn disconnect(&self, timeout: Duration) -> Result<String, String>;
}

#[derive(Debug)]
pub struct SystemWarpBackend {
    warp_bin: String,
    json_supported: AtomicBool,
}

impl Clone for SystemWarpBackend {
    fn clone(&self) -> Self {
        Self {
            warp_bin: self.warp_bin.clone(),
            json_supported: AtomicBool::new(self.json_supported.load(Ordering::Relaxed)),
        }
    }
}

impl Default for SystemWarpBackend {
    fn default() -> Self {
        Self {
            warp_bin: "warp-cli".to_string(),
            json_supported: AtomicBool::new(true),
        }
    }
}

impl SystemWarpBackend {
    pub fn new(warp_bin: impl Into<String>) -> Self {
        Self {
            warp_bin: warp_bin.into(),
            json_supported: AtomicBool::new(true),
        }
    }

    fn run_warp(&self, args: &[&str], timeout: Duration) -> Result<Output, String> {
        let mut cmd = Command::new(&self.warp_bin);
        cmd.arg("--accept-tos").args(args);
        run_with_timeout(&mut cmd, None, timeout)
            .map_err(|e| format!("Failed to run `{}`: {e}", self.warp_bin))
    }
}

pub fn should_fallback_from_json_flag(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("--json")
        && (lower.contains("unexpected argument")
            || lower.contains("unrecognized")
            || lower.contains("unknown")
            || lower.contains("invalid option")
            || lower.contains("found argument"))
}

fn next_poll_delay(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_millis(150),
        1 => Duration::from_millis(250),
        _ => Duration::from_millis(400),
    }
}

impl WarpBackend for SystemWarpBackend {
    fn get_status(&self) -> WarpState {
        if !self.json_supported.load(Ordering::Relaxed) {
            let Ok(plain) = self.run_warp(&["status"], Duration::from_secs(5)) else {
                return WarpState::Error;
            };
            let stdout = String::from_utf8_lossy(&plain.stdout);
            if !stdout.trim().is_empty() {
                let parsed = parse_warp_status_output(&stdout);
                if parsed != WarpState::Error {
                    return parsed;
                }
            }
            return parse_warp_status_output(&String::from_utf8_lossy(&plain.stderr));
        }

        let Ok(out) = self.run_warp(&["--json", "status"], Duration::from_secs(5)) else {
            return WarpState::Error;
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !stdout.trim().is_empty() {
            let parsed = parse_warp_status_output(&stdout);
            if parsed != WarpState::Error {
                return parsed;
            }
        }
        // Only retry without --json for legacy warp-cli versions that reject --json
        if !out.status.success()
            && should_fallback_from_json_flag(&stderr)
            && let Ok(plain) = self.run_warp(&["status"], Duration::from_secs(5))
        {
            self.json_supported.store(false, Ordering::Relaxed);
            return parse_warp_status_output(&String::from_utf8_lossy(&plain.stdout));
        }
        parse_warp_status_output(&stderr)
    }

    fn connect(&self, timeout: Duration) -> Result<String, String> {
        let out = self.run_warp(&["connect"], Duration::from_secs(10))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let raw = if err.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout).into_owned()
            } else {
                err.into_owned()
            };
            let msg = sanitize_output_snippet(&raw, 240);
            return Err(format!("warp-cli connect failed: {msg}"));
        }

        let deadline = Instant::now() + timeout;
        let mut last = WarpState::Connecting;
        let mut attempt = 0_u32;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            last = self.get_status();
            if last == WarpState::Connected {
                return Ok("Connected to Cloudflare WARP.".to_string());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            thread::sleep(next_poll_delay(attempt).min(remaining));
            attempt = attempt.saturating_add(1);
        }
        Err(format!(
            "Timed out waiting for WARP to connect (status: {}).",
            last.as_str()
        ))
    }

    fn disconnect(&self, timeout: Duration) -> Result<String, String> {
        let out = self.run_warp(&["disconnect"], Duration::from_secs(10))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let raw = if err.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout).into_owned()
            } else {
                err.into_owned()
            };
            let msg = sanitize_output_snippet(&raw, 240);
            return Err(format!("warp-cli disconnect failed: {msg}"));
        }

        let deadline = Instant::now() + timeout;
        let mut last = WarpState::Connected;
        let mut attempt = 0_u32;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            last = self.get_status();
            if last == WarpState::Disconnected {
                return Ok("Disconnected Cloudflare WARP.".to_string());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            thread::sleep(next_poll_delay(attempt).min(remaining));
            attempt = attempt.saturating_add(1);
        }
        Err(format!(
            "Timed out waiting for WARP to disconnect (status: {}).",
            last.as_str()
        ))
    }
}

pub fn parse_warp_status_output(output: &str) -> WarpState {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return WarpState::Error;
    }

    if let Ok(json) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(raw) = json.get("status").and_then(|v| v.as_str())
    {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "connected" => return WarpState::Connected,
            "connecting" => return WarpState::Connecting,
            "disconnected" => return WarpState::Disconnected,
            _ => {
                if lower.contains("disconnect") {
                    return WarpState::Disconnected;
                }
                if lower.contains("connecting") {
                    return WarpState::Connecting;
                }
                if lower.contains("connected") {
                    return WarpState::Connected;
                }
            }
        }
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("disconnected") {
        WarpState::Disconnected
    } else if lower.contains("connecting") {
        WarpState::Connecting
    } else if lower.contains("connected") {
        WarpState::Connected
    } else {
        WarpState::Error
    }
}
