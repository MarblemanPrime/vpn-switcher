use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::shortcut::ShortcutSpec;

pub const MAX_RECENT_SERVERS: usize = 5;
const MAX_JSON_FILE_BYTES: u64 = 256 * 1024;
const MAX_SERVER_NAME_LEN: usize = 64;

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static STATE_PROCESS_LOCK: Mutex<()> = Mutex::new(());

pub fn is_valid_server_name(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > MAX_SERVER_NAME_LEN || s.starts_with('-') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'#' | b'-' | b'_' | b'.'))
}

fn ensure_private_parent(parent: &Path) -> Result<()> {
    fs::create_dir_all(parent)?;
    if parent.file_name().and_then(|n| n.to_str()) == Some("vpn-switcher") {
        let _ = fs::set_permissions(parent, Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Safely opens or creates a private (`0600`) lock file while refusing symlinks or non-regular files.
pub fn open_private_lock_file(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        ensure_private_parent(parent)?;
    }
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.file_type().is_file())
    {
        bail!(
            "refusing to open non-regular or symlink lock file {}",
            path.display()
        );
    }
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("failed to open lock file {}", path.display()))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitcherState {
    pub last_proton_server: Option<String>,
    pub recent_proton_servers: Vec<String>,
    pub last_active_vpn: Option<String>,
    pub shortcut_binding: Option<String>,
}

impl SwitcherState {
    pub fn normalized(mut self) -> Self {
        self.last_proton_server = self.last_proton_server.and_then(|s| {
            let trimmed = s.trim();
            if is_valid_server_name(trimmed) {
                Some(trimmed.to_string())
            } else {
                None
            }
        });

        let mut deduped = Vec::new();
        for entry in self.recent_proton_servers {
            let trimmed = entry.trim();
            if is_valid_server_name(trimmed) {
                let owned = trimmed.to_string();
                if !deduped.contains(&owned) {
                    deduped.push(owned);
                }
            }
        }
        deduped.truncate(MAX_RECENT_SERVERS);
        if let Some(ref last) = self.last_proton_server
            && !deduped.contains(last)
        {
            deduped.insert(0, last.clone());
            deduped.truncate(MAX_RECENT_SERVERS);
        }
        self.recent_proton_servers = deduped;

        self.last_active_vpn = match self.last_active_vpn.as_deref() {
            Some("warp") => Some("warp".to_string()),
            Some("proton") => Some("proton".to_string()),
            _ => None,
        };

        self.shortcut_binding = self
            .shortcut_binding
            .and_then(|s| ShortcutSpec::parse(&s).ok().map(|spec| spec.to_display()));
        self
    }
}

#[derive(Debug, Clone)]
pub struct StateStore {
    path: PathBuf,
}

impl Default for StateStore {
    fn default() -> Self {
        Self::new(default_state_path())
    }
}

impl StateStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn state_lock_path(&self) -> PathBuf {
        self.path.with_file_name(".state.lock")
    }

    fn with_state_lock<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Result<T>,
    {
        let _mem_guard = STATE_PROCESS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let lock_file = open_private_lock_file(&self.state_lock_path())?;
        lock_file
            .lock()
            .context("failed to acquire state file lock")?;
        let res = f();
        let _ = lock_file.unlock();
        res
    }

    pub fn load(&self) -> SwitcherState {
        let Some(raw) = read_bounded_file(&self.path, MAX_JSON_FILE_BYTES, true) else {
            return SwitcherState::default();
        };
        serde_json::from_str::<SwitcherState>(&raw)
            .map(SwitcherState::normalized)
            .unwrap_or_default()
    }

    pub fn save(&self, state: &SwitcherState) -> Result<()> {
        let parent = self
            .path
            .parent()
            .context("state path must have a parent directory")?;
        ensure_private_parent(parent)?;

        let payload = serde_json::to_string_pretty(&state.clone().normalized())? + "\n";
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(
            ".state.{}.{}.{}.tmp",
            std::process::id(),
            seq,
            nanos
        ));

        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.write_all(payload.as_bytes())?;
            file.sync_all()?;
        }

        if let Err(err) = fs::rename(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.into());
        }
        Ok(())
    }

    pub fn record_proton_server(
        &self,
        server_name: &str,
        active_vpn: Option<&str>,
    ) -> Result<SwitcherState> {
        self.with_state_lock(|| {
            let cleaned = server_name.trim();
            let valid_server = is_valid_server_name(cleaned);
            let mut state = self.load();
            if valid_server {
                let owned = cleaned.to_string();
                state.last_proton_server = Some(owned.clone());
                let mut next = vec![owned.clone()];
                for existing in state.recent_proton_servers {
                    if existing != owned {
                        next.push(existing);
                    }
                }
                next.truncate(MAX_RECENT_SERVERS);
                state.recent_proton_servers = next;
            }
            if let Some(vpn) = active_vpn {
                state.last_active_vpn = Some(vpn.to_string());
            } else if !valid_server {
                state.last_active_vpn = None;
            }
            state = state.normalized();
            self.save(&state)?;
            Ok(state)
        })
    }

    pub fn set_last_active_vpn(&self, active_vpn: Option<&str>) -> Result<SwitcherState> {
        self.with_state_lock(|| {
            let mut state = self.load();
            state.last_active_vpn = active_vpn.map(ToString::to_string);
            state = state.normalized();
            self.save(&state)?;
            Ok(state)
        })
    }

    pub fn set_shortcut_binding(&self, binding: Option<&str>) -> Result<SwitcherState> {
        self.with_state_lock(|| {
            let mut state = self.load();
            state.shortcut_binding = binding.map(ToString::to_string);
            state = state.normalized();
            self.save(&state)?;
            Ok(state)
        })
    }
}

fn read_bounded_file(path: &Path, max_bytes: u64, reject_symlink: bool) -> Option<String> {
    if reject_symlink {
        let sm = fs::symlink_metadata(path).ok()?;
        if sm.file_type().is_symlink() || !sm.file_type().is_file() {
            return None;
        }
    } else {
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
    }

    let file = File::open(path).ok()?;
    let mut buf = String::new();
    file.take(max_bytes).read_to_string(&mut buf).ok()?;
    Some(buf)
}

pub fn default_state_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
    });
    base.join("vpn-switcher").join("state.json")
}

pub fn default_proton_persistence_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(cache_dir) = dirs::cache_dir() {
        paths.push(
            cache_dir
                .join("Proton")
                .join("VPN")
                .join("connection")
                .join("connection_persistence.json"),
        );
    }
    if let Some(home) = dirs::home_dir() {
        paths.push(
            home.join("snap")
                .join("proton-vpn")
                .join("common")
                .join(".cache")
                .join("Proton")
                .join("VPN")
                .join("connection")
                .join("connection_persistence.json"),
        );
        paths.push(
            home.join(".var")
                .join("app")
                .join("com.protonvpn.www")
                .join("cache")
                .join("Proton")
                .join("VPN")
                .join("connection")
                .join("connection_persistence.json"),
        );
    }
    paths
}

pub fn default_proton_recents_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(config_dir) = dirs::config_dir() {
        paths.push(config_dir.join("Proton").join("VPN").join("recents.json"));
    }
    if let Some(home) = dirs::home_dir() {
        paths.push(
            home.join("snap")
                .join("proton-vpn")
                .join("current")
                .join(".config")
                .join("Proton")
                .join("VPN")
                .join("recents.json"),
        );
        paths.push(
            home.join(".var")
                .join("app")
                .join("com.protonvpn.www")
                .join("config")
                .join("Proton")
                .join("VPN")
                .join("recents.json"),
        );
    }
    paths
}

pub fn read_proton_persisted_server_from_paths(paths: &[PathBuf]) -> Option<String> {
    for path in paths {
        let Some(raw) = read_bounded_file(path, MAX_JSON_FILE_BYTES, false) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(name) = val
            .get("server")
            .and_then(|s| s.get("server_name"))
            .and_then(|v| v.as_str())
        {
            let trimmed = name.trim();
            if is_valid_server_name(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn read_proton_recents_server_from_paths(paths: &[PathBuf]) -> Option<String> {
    for path in paths {
        let Some(raw) = read_bounded_file(path, MAX_JSON_FILE_BYTES, false) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let items = if let Some(arr) = val.as_array() {
            arr
        } else if let Some(arr) = val
            .get("items")
            .or_else(|| val.get("recents"))
            .and_then(|v| v.as_array())
        {
            arr
        } else {
            continue;
        };

        for item in items {
            if let Some(server) = item.get("server_name").and_then(|v| v.as_str()) {
                let trimmed = server.trim();
                if is_valid_server_name(trimmed) {
                    return Some(trimmed.to_string());
                }
            }
            if let Some(country) = item.get("country").and_then(|v| v.as_str()) {
                let trimmed = country.trim();
                if is_valid_server_name(trimmed) {
                    return Some(trimmed.to_uppercase());
                }
            }
        }
    }
    None
}

pub fn resolve_lock_path(runtime_dir: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = runtime_dir {
        return dir.join("vpn-switcher.lock");
    }
    default_state_path()
        .parent()
        .map(|p| p.join("tray.lock"))
        .unwrap_or_else(|| PathBuf::from(".vpn-switcher-tray.lock"))
}

pub fn runtime_lock_path() -> PathBuf {
    resolve_lock_path(dirs::runtime_dir())
}

pub fn resolve_switch_lock_path(runtime_dir: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = runtime_dir {
        return dir.join("vpn-switcher-switch.lock");
    }
    default_state_path()
        .parent()
        .map(|p| p.join("switch.lock"))
        .unwrap_or_else(|| PathBuf::from(".vpn-switcher-switch.lock"))
}

pub fn switch_lock_path() -> PathBuf {
    resolve_switch_lock_path(dirs::runtime_dir())
}
