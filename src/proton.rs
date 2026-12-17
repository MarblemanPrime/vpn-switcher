use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::Connection;
use zbus::zvariant::OwnedValue;

use crate::dbus::shared_session_connection;
use crate::nm::active_proton_server_via_dbus;
use crate::process::{command_exists_in_path, run_with_timeout, sanitize_output_snippet};
use crate::state::{
    default_proton_persistence_paths, default_proton_recents_paths, is_valid_server_name,
    read_proton_persisted_server_from_paths, read_proton_recents_server_from_paths,
};

pub const JSON_SENTINEL: &str = "__VPN_SWITCHER_JSON__:";
const PROTON_FLATPAK_ID: &str = "com.protonvpn.www";
const QUICK_CMD_TIMEOUT: Duration = Duration::from_secs(5);

const PROTON_PYTHON_HELPER: &str = r##"
import asyncio
import json
import sys
from proton.vpn.connection import states
from proton.vpn.core.api import ProtonVPNAPI
from proton.vpn.core.usage import ClientTypeMetadata

SENTINEL = "__VPN_SWITCHER_JSON__:"

def emit(payload):
    print(SENTINEL + json.dumps(payload), flush=True)

async def run():
    action = sys.argv[1] if len(sys.argv) > 1 else ""
    target = sys.argv[2].strip() if len(sys.argv) > 2 else ""

    api = ProtonVPNAPI(ClientTypeMetadata(type="gui"))
    if not api.is_user_logged_in():
        emit({"ok": False, "error": "ProtonVPN is not logged in. Please sign in via Proton VPN first."})
        return

    connector = await api.get_vpn_connector()
    loop = asyncio.get_running_loop()
    done_event = asyncio.Event()
    outcome = {"state": type(connector.current_state).__name__, "server": None, "error": None}

    class Subscriber:
        def status_update(self, status):
            name = type(status).__name__
            if isinstance(status, states.Connected):
                conn = getattr(status.context, "connection", None) or connector.current_connection
                outcome["state"] = name
                outcome["server"] = getattr(conn, "server_name", None)
                loop.call_soon_threadsafe(done_event.set)
            elif isinstance(status, states.Error):
                outcome["state"] = name
                evt = getattr(status.context, "event", None)
                err = getattr(getattr(evt, "context", None), "error", None)
                outcome["error"] = str(err or "Connection failed")
                loop.call_soon_threadsafe(done_event.set)
            elif action == "disconnect" and isinstance(status, states.Disconnected):
                outcome["state"] = name
                loop.call_soon_threadsafe(done_event.set)

    sub = Subscriber()
    connector.register(sub)
    try:
        if action == "disconnect":
            if isinstance(connector.current_state, states.Disconnected):
                emit({"ok": True, "state": "Disconnected"})
                return
            await connector.disconnect()
            try:
                await asyncio.wait_for(done_event.wait(), timeout=12.0)
            except asyncio.TimeoutError:
                pass
            emit({"ok": isinstance(connector.current_state, states.Disconnected), "state": type(connector.current_state).__name__})
            return

        if action == "connect":
            fallback = False
            server_list = api.server_list
            if target:
                if "#" in target:
                    if server_list and server_list.has_server(target):
                        try:
                            await api.connect_to_server(target)
                        except Exception:
                            fallback = True
                            await api.connect_to_fastest_server()
                    else:
                        fallback = True
                        await api.connect_to_fastest_server()
                elif len(target) == 2 and target.isalpha():
                    try:
                        await api.connect_to_country(target.upper())
                    except Exception:
                        fallback = True
                        await api.connect_to_fastest_server()
                else:
                    fallback = True
                    await api.connect_to_fastest_server()
            else:
                await api.connect_to_fastest_server()

            if isinstance(connector.current_state, states.Connected):
                conn = connector.current_connection
                emit({
                    "ok": True,
                    "state": "Connected",
                    "server": getattr(conn, "server_name", None) or target or None,
                    "fallback": fallback,
                })
                return

            try:
                await asyncio.wait_for(done_event.wait(), timeout=25.0)
            except asyncio.TimeoutError:
                emit({
                    "ok": False,
                    "state": type(connector.current_state).__name__,
                    "error": "Timed out waiting for ProtonVPN to connect.",
                    "fallback": fallback,
                })
                return

            if outcome["state"] == "Connected":
                emit({
                    "ok": True,
                    "state": "Connected",
                    "server": outcome["server"] or target or None,
                    "fallback": fallback,
                })
            else:
                emit({
                    "ok": False,
                    "state": outcome["state"],
                    "error": outcome["error"] or f"ProtonVPN ended in state {outcome['state']}",
                    "fallback": fallback,
                })
            return

        emit({"ok": False, "error": f"Unknown action: {action}"})
    finally:
        connector.unregister(sub)

asyncio.run(run())
"##;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtonInstallKind {
    NativePythonApi,
    SnapPythonApi,
    FlatpakPythonApi,
    ProtonVpnCli,
    NmcliDirect,
}

impl ProtonInstallKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NativePythonApi => "native_python_api",
            Self::SnapPythonApi => "snap_python_api",
            Self::FlatpakPythonApi => "flatpak_python_api",
            Self::ProtonVpnCli => "protonvpn_cli",
            Self::NmcliDirect => "nmcli_direct",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtonConnectOutcome {
    pub server: Option<String>,
    pub message: String,
    pub fallback: bool,
}

#[derive(Debug, Deserialize, zbus::zvariant::Type)]
struct DBusMenuNode(i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

#[derive(Debug, Clone, Deserialize)]
struct HelperResponse {
    ok: bool,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    fallback: bool,
}

pub trait ProtonBackend: Send + Sync {
    fn detect_install_kind(&self) -> ProtonInstallKind;
    fn get_active_server(&self) -> Option<String>;
    fn resolve_fallback_server(&self) -> Option<String>;
    fn disconnect(&self, timeout: Duration) -> Result<String, String>;
    fn connect(
        &self,
        server_name: Option<&str>,
        timeout: Duration,
    ) -> Result<ProtonConnectOutcome, String>;
    fn sync_gui(&self) -> bool {
        false
    }
}

#[derive(Debug)]
pub struct SystemProtonBackend {
    nmcli_bin: String,
    python_bin: String,
    snap_bin: String,
    flatpak_bin: String,
    cached_install_kind: OnceLock<ProtonInstallKind>,
}

impl Default for SystemProtonBackend {
    fn default() -> Self {
        Self {
            nmcli_bin: "nmcli".to_string(),
            python_bin: "python3".to_string(),
            snap_bin: "snap".to_string(),
            flatpak_bin: "flatpak".to_string(),
            cached_install_kind: OnceLock::new(),
        }
    }
}

impl SystemProtonBackend {
    fn command_succeeds(&self, bin: &str, args: &[&str]) -> bool {
        let mut cmd = Command::new(bin);
        cmd.args(args);
        run_with_timeout(&mut cmd, None, QUICK_CMD_TIMEOUT).is_ok_and(|out| out.status.success())
    }

    fn probe_install_kind(&self) -> ProtonInstallKind {
        if command_exists_in_path(&self.python_bin)
            && self.command_succeeds(&self.python_bin, &["-c", "import proton.vpn.core.api"])
        {
            return ProtonInstallKind::NativePythonApi;
        }
        if Path::new("/snap/proton-vpn/current").exists()
            || (command_exists_in_path(&self.snap_bin)
                && self.command_succeeds(&self.snap_bin, &["list", "proton-vpn"]))
        {
            return ProtonInstallKind::SnapPythonApi;
        }
        if command_exists_in_path(&self.flatpak_bin)
            && self.command_succeeds(&self.flatpak_bin, &["info", PROTON_FLATPAK_ID])
        {
            return ProtonInstallKind::FlatpakPythonApi;
        }
        if command_exists_in_path("protonvpn-cli") || command_exists_in_path("protonvpn") {
            return ProtonInstallKind::ProtonVpnCli;
        }
        ProtonInstallKind::NmcliDirect
    }

    fn active_nmcli_connection_name(&self) -> Option<String> {
        let mut cmd = Command::new(&self.nmcli_bin);
        cmd.args([
            "-t",
            "-f",
            "NAME,TYPE,DEVICE,STATE",
            "connection",
            "show",
            "--active",
        ]);
        let out = run_with_timeout(&mut cmd, None, QUICK_CMD_TIMEOUT).ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for raw_line in stdout.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let parts = split_nmcli_terse_line(line);
            if parts.len() < 4 {
                continue;
            }
            let (name, device, state) = (&parts[0], &parts[2], &parts[3]);
            if !state.is_empty() && !state.eq_ignore_ascii_case("activated") {
                continue;
            }
            if name.starts_with("ProtonVPN ") || device == "proton0" {
                return Some(name.clone());
            }
        }
        None
    }

    fn disconnect_via_dbus(&self, timeout: Duration) -> bool {
        let Some(conn) = shared_session_connection() else {
            return false;
        };
        let menus = find_proton_dbus_menus(&conn);
        if menus.is_empty() {
            return false;
        }

        let mut clicked = false;
        for (bus_name, layout) in menus {
            if let Some(item_id) =
                find_dbus_menu_node_id(&layout, &["Disconnect", "Cancel Connection"])
                && click_proton_dbus_menu_item(&conn, &bus_name, item_id)
            {
                clicked = true;
                break;
            }
        }

        if !clicked {
            return false;
        }

        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.get_active_server().is_none() {
                return true;
            }
            thread::sleep(Duration::from_millis(350));
        }
        self.get_active_server().is_none()
    }

    fn sync_proton_gui_if_desynced(&self, kind: ProtonInstallKind) -> bool {
        let Some(conn) = shared_session_connection() else {
            return false;
        };
        let menus = find_proton_dbus_menus(&conn);
        if menus.is_empty() {
            return false;
        }

        let mut quit_bus: Option<String> = None;

        for (bus_name, layout) in menus {
            if find_dbus_menu_node_id(&layout, &["Disconnect", "Cancel Connection"]).is_some() {
                return false;
            }
            if let Some(item_id) = find_dbus_menu_node_id(&layout, &["Quit"])
                && click_proton_dbus_menu_item(&conn, &bus_name, item_id)
            {
                quit_bus = Some(bus_name);
                break;
            }
        }

        let Some(bus_name) = quit_bus else {
            return false;
        };

        let deadline = Instant::now() + Duration::from_secs(4);
        let mut exited = false;
        while Instant::now() < deadline {
            if !dbus_name_has_owner(&conn, &bus_name) {
                exited = true;
                break;
            }
            thread::sleep(Duration::from_millis(150));
        }
        if !exited {
            return false;
        }

        let launch_argv: Vec<&str> = match kind {
            ProtonInstallKind::SnapPythonApi => {
                vec![
                    self.snap_bin.as_str(),
                    "run",
                    "proton-vpn",
                    "--start-minimized",
                ]
            }
            ProtonInstallKind::NativePythonApi if command_exists_in_path("protonvpn-app") => {
                vec!["protonvpn-app", "--start-minimized"]
            }
            ProtonInstallKind::FlatpakPythonApi => {
                vec![
                    self.flatpak_bin.as_str(),
                    "run",
                    PROTON_FLATPAK_ID,
                    "--start-minimized",
                ]
            }
            _ => return false,
        };

        if command_exists_in_path("systemd-run") {
            let mut cmd = Command::new("systemd-run");
            cmd.args(["--user", "--collect", "--no-block", "--"]);
            cmd.args(&launch_argv);
            return run_with_timeout(&mut cmd, None, QUICK_CMD_TIMEOUT)
                .is_ok_and(|out| out.status.success());
        }

        let Some((bin, args)) = launch_argv.split_first() else {
            return false;
        };
        Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }

    fn run_python_helper(
        &self,
        kind: ProtonInstallKind,
        action: &str,
        server_name: Option<&str>,
        timeout: Duration,
    ) -> Result<HelperResponse, String> {
        let mut inner = format!(
            "{} - {}",
            shell_quote(&self.python_bin),
            shell_quote(action)
        );
        if let Some(srv) = server_name {
            inner.push(' ');
            inner.push_str(&shell_quote(srv));
        }

        let mut cmd = match kind {
            ProtonInstallKind::NativePythonApi => {
                let mut c = Command::new(&self.python_bin);
                c.arg("-").arg(action).args(server_name);
                c
            }
            ProtonInstallKind::SnapPythonApi => {
                let mut c = Command::new(&self.snap_bin);
                c.args(["run", "--shell", "proton-vpn", "-c", &inner]);
                c
            }
            ProtonInstallKind::FlatpakPythonApi => {
                let mut c = Command::new(&self.flatpak_bin);
                c.args(["run", "--command=sh", PROTON_FLATPAK_ID, "-c", &inner]);
                c
            }
            _ => return Err("Unsupported Python helper backend".to_string()),
        };

        let out = run_with_timeout(&mut cmd, Some(PROTON_PYTHON_HELPER.as_bytes()), timeout)
            .map_err(|e| format!("Failed to invoke ProtonVPN helper ({}): {e}", kind.as_str()))?;

        let stdout = String::from_utf8_lossy(&out.stdout);
        if let Some(json_str) = parse_sentinel_json(&stdout) {
            return serde_json::from_str::<HelperResponse>(&json_str)
                .map_err(|e| format!("Invalid JSON from ProtonVPN helper: {e}"));
        }

        let stderr = String::from_utf8_lossy(&out.stderr);
        let raw_detail = if stderr.trim().is_empty() {
            stdout.as_ref()
        } else {
            stderr.as_ref()
        };
        Err(format!(
            "Unexpected output from ProtonVPN helper (exit {:?}): {}",
            out.status.code(),
            sanitize_output_snippet(raw_detail, 240)
        ))
    }

    fn nmcli_saved_proton_profiles(&self) -> Vec<String> {
        let mut cmd = Command::new(&self.nmcli_bin);
        cmd.args(["-t", "-f", "NAME,TYPE", "connection", "show"]);
        let Ok(out) = run_with_timeout(&mut cmd, None, QUICK_CMD_TIMEOUT) else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let parts = split_nmcli_terse_line(line.trim());
                let name = parts.first()?;
                if name.starts_with("ProtonVPN ") {
                    Some(name.clone())
                } else {
                    None
                }
            })
            .collect()
    }
}

impl ProtonBackend for SystemProtonBackend {
    fn detect_install_kind(&self) -> ProtonInstallKind {
        *self
            .cached_install_kind
            .get_or_init(|| self.probe_install_kind())
    }

    fn get_active_server(&self) -> Option<String> {
        if let Some(nm_result) = active_proton_server_via_dbus() {
            return match nm_result {
                Some(srv) if srv != "ProtonVPN" => Some(srv),
                Some(srv) => {
                    let persistence = read_proton_persisted_server_from_paths(
                        &default_proton_persistence_paths(),
                    );
                    Some(persistence.unwrap_or(srv))
                }
                None => None,
            };
        }

        let mut cmd = Command::new(&self.nmcli_bin);
        cmd.args([
            "-t",
            "-f",
            "NAME,TYPE,DEVICE,STATE",
            "connection",
            "show",
            "--active",
        ]);
        if let Ok(out) = run_with_timeout(&mut cmd, None, QUICK_CMD_TIMEOUT)
            && out.status.success()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Some(srv) = parse_nmcli_proton_server(&stdout, None) {
                if srv != "ProtonVPN" {
                    return Some(srv);
                }
                let persistence =
                    read_proton_persisted_server_from_paths(&default_proton_persistence_paths());
                return Some(persistence.unwrap_or(srv));
            }
        }

        // Distro-agnostic interface fallback (e.g., systemd-networkd or wg-quick without nmcli)
        if Path::new("/sys/class/net/proton0").exists() {
            let persistence =
                read_proton_persisted_server_from_paths(&default_proton_persistence_paths());
            return Some(persistence.unwrap_or_else(|| "ProtonVPN".to_string()));
        }
        None
    }

    fn resolve_fallback_server(&self) -> Option<String> {
        read_proton_persisted_server_from_paths(&default_proton_persistence_paths())
            .or_else(|| read_proton_recents_server_from_paths(&default_proton_recents_paths()))
    }

    fn disconnect(&self, timeout: Duration) -> Result<String, String> {
        if self.get_active_server().is_none() {
            return Ok("ProtonVPN already disconnected.".to_string());
        }

        if self.disconnect_via_dbus(timeout.min(Duration::from_secs(8))) {
            return Ok("Disconnected ProtonVPN.".to_string());
        }

        let kind = self.detect_install_kind();
        match kind {
            ProtonInstallKind::NativePythonApi
            | ProtonInstallKind::SnapPythonApi
            | ProtonInstallKind::FlatpakPythonApi => {
                let res = self.run_python_helper(kind, "disconnect", None, timeout)?;
                if res.ok || self.get_active_server().is_none() {
                    return Ok("Disconnected ProtonVPN.".to_string());
                }
                Err(res
                    .error
                    .map(|e| sanitize_output_snippet(&e, 240))
                    .unwrap_or_else(|| "Failed to disconnect ProtonVPN.".to_string()))
            }
            ProtonInstallKind::ProtonVpnCli => {
                let bin = if command_exists_in_path("protonvpn-cli") {
                    "protonvpn-cli"
                } else {
                    "protonvpn"
                };
                let mut cmd = Command::new(bin);
                cmd.arg("disconnect");
                let out = run_with_timeout(&mut cmd, None, timeout)
                    .map_err(|e| format!("Failed to run `{bin} disconnect`: {e}"))?;
                if out.status.success() || self.get_active_server().is_none() {
                    Ok("Disconnected ProtonVPN.".to_string())
                } else {
                    Err(sanitize_output_snippet(
                        &String::from_utf8_lossy(&out.stderr),
                        240,
                    ))
                }
            }
            ProtonInstallKind::NmcliDirect => {
                if let Some(conn_name) = self.active_nmcli_connection_name() {
                    let mut cmd = Command::new(&self.nmcli_bin);
                    cmd.args(["connection", "down", "--", &conn_name]);
                    let out = run_with_timeout(&mut cmd, None, timeout)
                        .map_err(|e| format!("Failed to run nmcli connection down: {e}"))?;
                    if out.status.success() || self.get_active_server().is_none() {
                        return Ok("Disconnected ProtonVPN.".to_string());
                    }
                    return Err(sanitize_output_snippet(
                        &String::from_utf8_lossy(&out.stderr),
                        240,
                    ));
                }
                Err("Unable to determine active ProtonVPN connection to disconnect.".to_string())
            }
        }
    }

    fn connect(
        &self,
        server_name: Option<&str>,
        timeout: Duration,
    ) -> Result<ProtonConnectOutcome, String> {
        let validated_server = match server_name {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if is_valid_server_name(trimmed) {
                    Some(trimmed)
                } else {
                    return Err(format!("Invalid ProtonVPN server name: {trimmed}"));
                }
            }
            None => None,
        };

        let kind = self.detect_install_kind();
        match kind {
            ProtonInstallKind::NativePythonApi
            | ProtonInstallKind::SnapPythonApi
            | ProtonInstallKind::FlatpakPythonApi => {
                let res = self.run_python_helper(kind, "connect", validated_server, timeout)?;
                if !res.ok {
                    return Err(res
                        .error
                        .map(|e| sanitize_output_snippet(&e, 240))
                        .unwrap_or_else(|| "Failed to connect ProtonVPN.".to_string()));
                }
                let connected_server = res
                    .server
                    .map(|s| s.trim().to_string())
                    .filter(|s| is_valid_server_name(s))
                    .or_else(|| self.get_active_server())
                    .or_else(|| validated_server.map(ToString::to_string));
                let message = match (res.fallback, connected_server.as_deref()) {
                    (true, Some(srv)) => format!("Last server unavailable; connected to {srv}."),
                    (_, Some(srv)) => format!("Connected to ProtonVPN ({srv})."),
                    (_, None) => "Connected to ProtonVPN.".to_string(),
                };
                self.sync_proton_gui_if_desynced(kind);
                Ok(ProtonConnectOutcome {
                    server: connected_server,
                    message,
                    fallback: res.fallback,
                })
            }
            ProtonInstallKind::ProtonVpnCli => {
                let bin = if command_exists_in_path("protonvpn-cli") {
                    "protonvpn-cli"
                } else {
                    "protonvpn"
                };
                let mut cmd = Command::new(bin);
                cmd.arg("connect");
                if let Some(srv) = validated_server {
                    cmd.args(["--", srv]);
                } else {
                    cmd.arg("-f");
                }
                let out = run_with_timeout(&mut cmd, None, timeout)
                    .map_err(|e| format!("Failed to run `{bin} connect`: {e}"))?;
                if !out.status.success() {
                    let err = sanitize_output_snippet(&String::from_utf8_lossy(&out.stderr), 240);
                    return Err(format!("{bin} connect failed: {err}"));
                }
                let connected = self
                    .get_active_server()
                    .or_else(|| validated_server.map(ToString::to_string));
                let message = connected
                    .as_deref()
                    .map(|s| format!("Connected to ProtonVPN ({s})."))
                    .unwrap_or_else(|| "Connected to ProtonVPN.".to_string());
                Ok(ProtonConnectOutcome {
                    server: connected,
                    message,
                    fallback: false,
                })
            }
            ProtonInstallKind::NmcliDirect => {
                let profiles = self.nmcli_saved_proton_profiles();
                let target_profile = if let Some(srv) = validated_server {
                    let desired = format!("ProtonVPN {srv}");
                    profiles
                        .iter()
                        .find(|p| **p == desired)
                        .cloned()
                        .or_else(|| profiles.into_iter().next())
                } else {
                    profiles.into_iter().next()
                };
                let Some(profile) = target_profile else {
                    return Err(
                        "No ProtonVPN client or NetworkManager ProtonVPN profile found."
                            .to_string(),
                    );
                };
                let mut cmd = Command::new(&self.nmcli_bin);
                cmd.args(["connection", "up", "--", &profile]);
                let out = run_with_timeout(&mut cmd, None, timeout)
                    .map_err(|e| format!("Failed to run nmcli connection up: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "nmcli failed to bring up {profile}: {}",
                        sanitize_output_snippet(&String::from_utf8_lossy(&out.stderr), 240)
                    ));
                }
                let srv = profile
                    .strip_prefix("ProtonVPN ")
                    .map(str::trim)
                    .map(ToString::to_string);
                Ok(ProtonConnectOutcome {
                    server: srv.clone(),
                    message: format!(
                        "Connected to ProtonVPN ({}).",
                        srv.as_deref().unwrap_or(&profile)
                    ),
                    fallback: false,
                })
            }
        }
    }

    fn sync_gui(&self) -> bool {
        if self.get_active_server().is_none() {
            return false;
        }
        self.sync_proton_gui_if_desynced(self.detect_install_kind())
    }
}

pub fn split_nmcli_terse_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    fields.push(current);
    fields
}

pub fn parse_nmcli_proton_server(
    stdout: &str,
    persistence_fallback: Option<&str>,
) -> Option<String> {
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let parts = split_nmcli_terse_line(line);
        if parts.len() < 4 {
            continue;
        }
        let (name, device, state) = (&parts[0], &parts[2], &parts[3]);
        if !state.is_empty() && !state.eq_ignore_ascii_case("activated") {
            continue;
        }
        if let Some(rest) = name.strip_prefix("ProtonVPN ") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
            return Some(persistence_fallback.unwrap_or("ProtonVPN").to_string());
        }
        if device == "proton0" {
            return Some(persistence_fallback.unwrap_or("ProtonVPN").to_string());
        }
    }
    None
}

pub fn parse_sentinel_json(stdout: &str) -> Option<String> {
    for line in stdout.lines().rev() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(JSON_SENTINEL) {
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn find_proton_dbus_menus(conn: &Connection) -> Vec<(String, DBusMenuNode)> {
    let Ok(reply) = conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "ListNames",
        &(),
    ) else {
        return Vec::new();
    };
    let Ok(names) = reply.body().deserialize::<Vec<String>>() else {
        return Vec::new();
    };

    let empty_props: Vec<&str> = Vec::new();
    let mut menus = Vec::new();
    for bus_name in names {
        if !bus_name.starts_with("org.kde.StatusNotifierItem-proton.vpn.app.gtk-") {
            continue;
        }
        if let Ok(layout_reply) = conn.call_method(
            Some(bus_name.as_str()),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            "GetLayout",
            &(0_i32, -1_i32, &empty_props),
        ) && let Ok((_rev, layout)) = layout_reply.body().deserialize::<(u32, DBusMenuNode)>()
        {
            menus.push((bus_name, layout));
        }
    }
    menus
}

fn click_proton_dbus_menu_item(conn: &Connection, bus_name: &str, item_id: i32) -> bool {
    let empty_data = zbus::zvariant::Value::from("");
    conn.call_method(
        Some(bus_name),
        "/MenuBar",
        Some("com.canonical.dbusmenu"),
        "Event",
        &(item_id, "clicked", empty_data, 0_u32),
    )
    .is_ok()
}

fn dbus_name_has_owner(conn: &Connection, bus_name: &str) -> bool {
    let Ok(reply) = conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &(bus_name,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

fn find_dbus_menu_node_id(node: &DBusMenuNode, labels: &[&str]) -> Option<i32> {
    let mut label = String::new();
    let mut enabled = true;
    let mut visible = true;
    if let Some(val) = node.1.get("label")
        && let Ok(s) = val.downcast_ref::<&str>()
    {
        label = s.replace('_', "");
    }
    if let Some(val) = node.1.get("enabled")
        && let Ok(b) = val.downcast_ref::<bool>()
    {
        enabled = b;
    }
    if let Some(val) = node.1.get("visible")
        && let Ok(b) = val.downcast_ref::<bool>()
    {
        visible = b;
    }
    let trimmed = label.trim();
    if enabled && visible && labels.contains(&trimmed) {
        return Some(node.0);
    }

    for child in &node.2 {
        if let Some(found) = find_dbus_menu_item_id(child, labels) {
            return Some(found);
        }
    }
    None
}

fn unwrap_variant<'a>(mut val: &'a zbus::zvariant::Value<'a>) -> &'a zbus::zvariant::Value<'a> {
    while let zbus::zvariant::Value::Value(inner) = val {
        val = inner;
    }
    val
}

fn find_dbus_menu_item_id(node: &zbus::zvariant::Value<'_>, labels: &[&str]) -> Option<i32> {
    let zbus::zvariant::Value::Structure(structure) = unwrap_variant(node) else {
        return None;
    };
    let fields = structure.fields();
    if fields.len() < 3 {
        return None;
    }
    let item_id = fields[0].downcast_ref::<i32>().ok()?;

    if let zbus::zvariant::Value::Dict(props) = unwrap_variant(&fields[1]) {
        let mut label = String::new();
        let mut enabled = true;
        let mut visible = true;
        for (k, v) in props.iter() {
            let Ok(key) = unwrap_variant(k).downcast_ref::<&str>() else {
                continue;
            };
            let val = unwrap_variant(v);
            match key {
                "label" => {
                    if let Ok(s) = val.downcast_ref::<&str>() {
                        label = s.replace('_', "");
                    }
                }
                "enabled" => {
                    if let Ok(b) = val.downcast_ref::<bool>() {
                        enabled = b;
                    }
                }
                "visible" => {
                    if let Ok(b) = val.downcast_ref::<bool>() {
                        visible = b;
                    }
                }
                _ => {}
            }
        }
        let trimmed = label.trim();
        if enabled && visible && labels.contains(&trimmed) {
            return Some(item_id);
        }
    }

    if let zbus::zvariant::Value::Array(children) = unwrap_variant(&fields[2]) {
        for child in children.iter() {
            if let Some(found) = find_dbus_menu_item_id(child, labels) {
                return Some(found);
            }
        }
    }
    None
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
