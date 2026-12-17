use serde::Serialize;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::proton::{ProtonBackend, SystemProtonBackend};
use crate::state::{
    StateStore, default_state_path, is_valid_server_name, open_private_lock_file, switch_lock_path,
};
use crate::warp::{SystemWarpBackend, WarpBackend, WarpState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActiveVpn {
    Warp,
    Proton,
    Both,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VpnStatus {
    pub warp_state: WarpState,
    pub proton_state: &'static str,
    pub proton_server: Option<String>,
    pub last_proton_server: Option<String>,
    pub recent_proton_servers: Vec<String>,
    pub switching: bool,
    pub switching_message: String,
    pub active_vpn: ActiveVpn,
}

impl VpnStatus {
    pub fn compute_active_vpn(warp_state: WarpState, proton_connected: bool) -> ActiveVpn {
        match (warp_state.is_active(), proton_connected) {
            (true, true) => ActiveVpn::Both,
            (true, false) => ActiveVpn::Warp,
            (false, true) => ActiveVpn::Proton,
            (false, false) => ActiveVpn::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchResult {
    pub ok: bool,
    pub target: &'static str,
    pub server: Option<String>,
    pub message: String,
    pub fallback: bool,
}

pub type StatusCallback = Arc<dyn Fn(VpnStatus) + Send + Sync>;

pub struct VpnManager {
    state_store: StateStore,
    warp: Box<dyn WarpBackend>,
    proton: Box<dyn ProtonBackend>,
    switch_lock: Mutex<()>,
    switch_lock_file: PathBuf,
    switching_state: Mutex<(bool, String)>,
    on_status_change: Mutex<Option<StatusCallback>>,
}

struct SwitchGuard<'a> {
    _mem_guard: MutexGuard<'a, ()>,
    _file_lock: Option<File>,
}

impl Default for VpnManager {
    fn default() -> Self {
        Self::new(
            StateStore::default(),
            Box::new(SystemWarpBackend::default()),
            Box::new(SystemProtonBackend::default()),
        )
    }
}

impl VpnManager {
    pub fn new(
        state_store: StateStore,
        warp: Box<dyn WarpBackend>,
        proton: Box<dyn ProtonBackend>,
    ) -> Self {
        let switch_lock_file = if state_store.path() == default_state_path() {
            switch_lock_path()
        } else {
            state_store.path().with_file_name("switch.lock")
        };
        Self {
            state_store,
            warp,
            proton,
            switch_lock: Mutex::new(()),
            switch_lock_file,
            switching_state: Mutex::new((false, String::new())),
            on_status_change: Mutex::new(None),
        }
    }

    fn try_acquire_switch_lock(&self) -> Option<SwitchGuard<'_>> {
        let mem_guard = self.switch_lock.try_lock().ok()?;
        let file = open_private_lock_file(&self.switch_lock_file).ok()?;
        if file.try_lock().is_err() {
            return None;
        }
        Some(SwitchGuard {
            _mem_guard: mem_guard,
            _file_lock: Some(file),
        })
    }

    pub fn state_store(&self) -> &StateStore {
        &self.state_store
    }

    pub fn set_on_status_change(&self, cb: StatusCallback) {
        if let Ok(mut guard) = self.on_status_change.lock() {
            *guard = Some(cb);
        }
    }

    pub fn detect_proton_install_kind(&self) -> &'static str {
        self.proton.detect_install_kind().as_str()
    }

    pub fn sync_proton_gui(&self) -> bool {
        self.proton.sync_gui()
    }

    fn emit_status(&self, status: VpnStatus) {
        let cb = self.on_status_change.lock().ok().and_then(|g| g.clone());
        if let Some(callback) = cb {
            callback(status);
        }
    }

    fn set_switching(&self, active: bool, message: impl Into<String>) {
        if let Ok(mut guard) = self.switching_state.lock() {
            *guard = (active, message.into());
        }
    }

    fn emit_switching_snapshot(&self, initial: &VpnStatus, message: String) {
        self.set_switching(true, message.clone());
        let mut snapshot = initial.clone();
        snapshot.switching = true;
        snapshot.switching_message = message;
        self.emit_status(snapshot);
    }

    fn current_switching(&self) -> (bool, String) {
        self.switching_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or((false, String::new()))
    }

    pub fn get_status(&self) -> VpnStatus {
        let warp_state = self.warp.get_status();
        let proton_server = self.proton.get_active_server();
        let proton_connected = proton_server.is_some();
        let proton_state = if proton_connected {
            "connected"
        } else {
            "disconnected"
        };

        let mut state = self.state_store.load();
        if let Some(ref srv) = proton_server {
            let needs_update = state.last_proton_server.as_deref() != Some(srv.as_str())
                || state.recent_proton_servers.first().map(String::as_str) != Some(srv.as_str())
                || state.last_active_vpn.as_deref() != Some("proton");
            if needs_update
                && let Ok(updated) = self.state_store.record_proton_server(srv, Some("proton"))
            {
                state = updated;
            }
        } else if state.last_proton_server.is_none()
            && let Some(fallback) = self.proton.resolve_fallback_server()
            && let Ok(updated) = self
                .state_store
                .record_proton_server(&fallback, state.last_active_vpn.as_deref())
        {
            state = updated;
        }

        if warp_state == WarpState::Connected
            && !proton_connected
            && state.last_active_vpn.as_deref() != Some("warp")
            && let Ok(updated) = self.state_store.set_last_active_vpn(Some("warp"))
        {
            state = updated;
        }

        let (switching, switching_message) = self.current_switching();
        VpnStatus {
            warp_state,
            proton_state,
            proton_server,
            last_proton_server: state.last_proton_server,
            recent_proton_servers: state.recent_proton_servers,
            switching,
            switching_message,
            active_vpn: VpnStatus::compute_active_vpn(warp_state, proton_connected),
        }
    }

    fn resolve_target_proton_server(
        &self,
        explicit_server: Option<&str>,
        known_last: Option<&str>,
    ) -> Option<String> {
        if let Some(srv) = explicit_server {
            let trimmed = srv.trim();
            if is_valid_server_name(trimmed) {
                return Some(trimmed.to_string());
            }
        }
        if let Some(last) = known_last {
            return Some(last.to_string());
        }
        let state = self.state_store.load();
        state
            .last_proton_server
            .or_else(|| self.proton.resolve_fallback_server())
    }

    pub fn switch_to_warp(&self) -> SwitchResult {
        let Some(_guard) = self.try_acquire_switch_lock() else {
            return SwitchResult {
                ok: false,
                target: "busy",
                server: None,
                message: "A VPN switch is already in progress.".to_string(),
                fallback: false,
            };
        };

        let initial = self.get_status();
        self.emit_switching_snapshot(&initial, "Switching to Cloudflare WARP...".to_string());

        let result = self.run_switch_to_warp(&initial);

        self.set_switching(false, "");
        self.emit_status(self.get_status());
        result
    }

    fn run_switch_to_warp(&self, initial: &VpnStatus) -> SwitchResult {
        if let Some(ref active_proton) = initial.proton_server {
            let _ = self
                .state_store
                .record_proton_server(active_proton, Some("proton"));
            if let Err(err) = self.proton.disconnect(Duration::from_secs(15)) {
                return SwitchResult {
                    ok: false,
                    target: "warp",
                    server: None,
                    message: err,
                    fallback: false,
                };
            }
            thread::sleep(Duration::from_millis(500));
        }

        if initial.warp_state == WarpState::Connected {
            let _ = self.state_store.set_last_active_vpn(Some("warp"));
            return SwitchResult {
                ok: true,
                target: "warp",
                server: None,
                message: "Cloudflare WARP is already connected.".to_string(),
                fallback: false,
            };
        }

        match self.warp.connect(Duration::from_secs(15)) {
            Ok(msg) => {
                let _ = self.state_store.set_last_active_vpn(Some("warp"));
                SwitchResult {
                    ok: true,
                    target: "warp",
                    server: None,
                    message: msg,
                    fallback: false,
                }
            }
            Err(err) => SwitchResult {
                ok: false,
                target: "warp",
                server: None,
                message: err,
                fallback: false,
            },
        }
    }

    pub fn switch_to_proton(&self, server_name: Option<&str>) -> SwitchResult {
        if let Some(raw) = server_name {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !is_valid_server_name(trimmed) {
                return SwitchResult {
                    ok: false,
                    target: "proton",
                    server: None,
                    message: format!("Invalid ProtonVPN server name: {trimmed}"),
                    fallback: false,
                };
            }
        }

        let Some(_guard) = self.try_acquire_switch_lock() else {
            return SwitchResult {
                ok: false,
                target: "busy",
                server: None,
                message: "A VPN switch is already in progress.".to_string(),
                fallback: false,
            };
        };

        let initial = self.get_status();
        let target_server =
            self.resolve_target_proton_server(server_name, initial.last_proton_server.as_deref());
        let label = target_server.as_deref().unwrap_or("Fastest");
        self.emit_switching_snapshot(&initial, format!("Switching to ProtonVPN ({label})..."));

        let result = self.run_switch_to_proton(&initial, target_server);

        self.set_switching(false, "");
        self.emit_status(self.get_status());
        result
    }

    fn run_switch_to_proton(
        &self,
        initial: &VpnStatus,
        target_server: Option<String>,
    ) -> SwitchResult {
        if initial.warp_state.is_active() {
            if let Err(err) = self.warp.disconnect(Duration::from_secs(10)) {
                return SwitchResult {
                    ok: false,
                    target: "proton",
                    server: target_server,
                    message: err,
                    fallback: false,
                };
            }
            thread::sleep(Duration::from_millis(500));
        }

        if let Some(ref active_proton) = initial.proton_server
            && (target_server.is_none() || target_server.as_deref() == Some(active_proton.as_str()))
        {
            let _ = self
                .state_store
                .record_proton_server(active_proton, Some("proton"));
            return SwitchResult {
                ok: true,
                target: "proton",
                server: Some(active_proton.clone()),
                message: format!("ProtonVPN ({active_proton}) is already connected."),
                fallback: false,
            };
        }

        match self
            .proton
            .connect(target_server.as_deref(), Duration::from_secs(35))
        {
            Ok(outcome) => {
                let recorded = outcome.server.clone().or(target_server);
                if let Some(ref srv) = recorded {
                    let _ = self.state_store.record_proton_server(srv, Some("proton"));
                } else {
                    let _ = self.state_store.set_last_active_vpn(Some("proton"));
                }
                SwitchResult {
                    ok: true,
                    target: "proton",
                    server: outcome.server,
                    message: outcome.message,
                    fallback: outcome.fallback,
                }
            }
            Err(err) => SwitchResult {
                ok: false,
                target: "proton",
                server: target_server,
                message: err,
                fallback: false,
            },
        }
    }

    pub fn toggle(&self) -> SwitchResult {
        let Some(_guard) = self.try_acquire_switch_lock() else {
            return SwitchResult {
                ok: false,
                target: "busy",
                server: None,
                message: "A VPN switch is already in progress.".to_string(),
                fallback: false,
            };
        };

        let initial = self.get_status();
        let result = if initial.warp_state.is_active() {
            let target =
                self.resolve_target_proton_server(None, initial.last_proton_server.as_deref());
            let label = target.as_deref().unwrap_or("Fastest");
            self.emit_switching_snapshot(&initial, format!("Switching to ProtonVPN ({label})..."));
            self.run_switch_to_proton(&initial, target)
        } else if initial.proton_state == "connected" {
            self.emit_switching_snapshot(&initial, "Switching to Cloudflare WARP...".to_string());
            self.run_switch_to_warp(&initial)
        } else if let Some(ref last) = initial.last_proton_server {
            self.emit_switching_snapshot(&initial, format!("Switching to ProtonVPN ({last})..."));
            self.run_switch_to_proton(&initial, Some(last.clone()))
        } else {
            self.emit_switching_snapshot(&initial, "Switching to Cloudflare WARP...".to_string());
            self.run_switch_to_warp(&initial)
        };

        self.set_switching(false, "");
        self.emit_status(self.get_status());
        result
    }

    pub fn disconnect_all(&self) -> SwitchResult {
        let Some(_guard) = self.try_acquire_switch_lock() else {
            return SwitchResult {
                ok: false,
                target: "busy",
                server: None,
                message: "A VPN switch is already in progress.".to_string(),
                fallback: false,
            };
        };

        let initial = self.get_status();
        self.emit_switching_snapshot(&initial, "Disconnecting VPNs...".to_string());

        let result = {
            let mut errors = Vec::new();
            if let Some(ref active_proton) = initial.proton_server {
                let _ = self.state_store.record_proton_server(active_proton, None);
                if let Err(err) = self.proton.disconnect(Duration::from_secs(15)) {
                    errors.push(err);
                }
            }

            if initial.warp_state.is_active()
                && let Err(err) = self.warp.disconnect(Duration::from_secs(10))
            {
                errors.push(err);
            }

            let _ = self.state_store.set_last_active_vpn(None);
            if errors.is_empty() {
                SwitchResult {
                    ok: true,
                    target: "disconnect",
                    server: None,
                    message: "All VPN connections disconnected.".to_string(),
                    fallback: false,
                }
            } else {
                SwitchResult {
                    ok: false,
                    target: "disconnect",
                    server: None,
                    message: errors.join(" "),
                    fallback: false,
                }
            }
        };

        self.set_switching(false, "");
        self.emit_status(self.get_status());
        result
    }
}
