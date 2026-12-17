use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, Permissions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_RECENT_SERVERS: usize = 5;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitcherState {
    pub last_proton_server: Option<String>,
    pub recent_proton_servers: Vec<String>,
    pub last_active_vpn: Option<String>,
}

impl SwitcherState {
    pub fn normalized(mut self) -> Self {
        self.last_proton_server = self.last_proton_server.and_then(|s| {
            let trimmed = s.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });

        let mut deduped = Vec::new();
        for entry in self.recent_proton_servers {
            let trimmed = entry.trim().to_string();
            if !trimmed.is_empty() && !deduped.contains(&trimmed) {
                deduped.push(trimmed);
            }
        }
        if let Some(ref last) = self.last_proton_server
            && !deduped.contains(last)
        {
            deduped.insert(0, last.clone());
        }
        deduped.truncate(MAX_RECENT_SERVERS);
        self.recent_proton_servers = deduped;

        self.last_active_vpn = match self.last_active_vpn.as_deref() {
            Some("warp") => Some("warp".to_string()),
            Some("proton") => Some("proton".to_string()),
            _ => None,
        };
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

    pub fn load(&self) -> SwitcherState {
        let Ok(raw) = fs::read_to_string(&self.path) else {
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
        fs::create_dir_all(parent)?;
        let _ = fs::set_permissions(parent, Permissions::from_mode(0o700));

        let payload = serde_json::to_string_pretty(&state.clone().normalized())? + "\n";
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_path = parent.join(format!(".state.{}.{}.tmp", std::process::id(), nanos));

        {
            let mut file = fs::File::create(&tmp_path)?;
            let _ = file.set_permissions(Permissions::from_mode(0o600));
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
        let cleaned = server_name.trim().to_string();
        let mut state = self.load();
        if !cleaned.is_empty() {
            state.last_proton_server = Some(cleaned.clone());
            let mut next = vec![cleaned.clone()];
            for existing in state.recent_proton_servers {
                if existing != cleaned {
                    next.push(existing);
                }
            }
            next.truncate(MAX_RECENT_SERVERS);
            state.recent_proton_servers = next;
        }
        if let Some(vpn) = active_vpn {
            state.last_active_vpn = Some(vpn.to_string());
        } else if active_vpn.is_none() && cleaned.is_empty() {
            state.last_active_vpn = None;
        }
        state = state.normalized();
        self.save(&state)?;
        Ok(state)
    }

    pub fn set_last_active_vpn(&self, active_vpn: Option<&str>) -> Result<SwitcherState> {
        let mut state = self.load();
        state.last_active_vpn = active_vpn.map(ToString::to_string);
        state = state.normalized();
        self.save(&state)?;
        Ok(state)
    }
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
        let Ok(raw) = fs::read_to_string(path) else {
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
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn read_proton_recents_server_from_paths(paths: &[PathBuf]) -> Option<String> {
    for path in paths {
        let Ok(raw) = fs::read_to_string(path) else {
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
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
            if let Some(country) = item.get("country").and_then(|v| v.as_str()) {
                let trimmed = country.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_uppercase());
                }
            }
        }
    }
    None
}

pub fn runtime_lock_path() -> PathBuf {
    if let Some(runtime_dir) = dirs::runtime_dir() {
        return runtime_dir.join("vpn-switcher.lock");
    }
    let user = env::var("USER").unwrap_or_else(|_| "user".to_string());
    PathBuf::from(format!("/tmp/vpn-switcher-{user}.lock"))
}
