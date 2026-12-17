use std::sync::Mutex;
use std::sync::mpsc::Sender;
use zbus::blocking::Connection;

use crate::state::is_valid_server_name;
use crate::tray::TrayCommand;

pub const CONTROL_BUS_NAME: &str = "io.github.vpnswitcher.Control";
pub const CONTROL_OBJECT_PATH: &str = "/io/github/vpnswitcher/Control";
pub const CONTROL_INTERFACE: &str = "io.github.vpnswitcher.Control";

pub struct TrayControlService {
    tx: Mutex<Sender<TrayCommand>>,
}

impl TrayControlService {
    fn dispatch(&self, cmd: TrayCommand) -> bool {
        self.tx.lock().is_ok_and(|tx| tx.send(cmd).is_ok())
    }
}

#[zbus::interface(name = "io.github.vpnswitcher.Control")]
impl TrayControlService {
    fn toggle(&self) -> bool {
        self.dispatch(TrayCommand::Toggle)
    }

    fn switch_to_warp(&self) -> bool {
        self.dispatch(TrayCommand::SwitchToWarp)
    }

    fn switch_to_proton(&self, server: &str) -> bool {
        let trimmed = server.trim();
        let target = if trimmed.is_empty() {
            None
        } else if is_valid_server_name(trimmed) {
            Some(trimmed.to_string())
        } else {
            return false;
        };
        self.dispatch(TrayCommand::SwitchToProton(target))
    }

    fn disconnect_all(&self) -> bool {
        self.dispatch(TrayCommand::DisconnectAll)
    }

    fn refresh(&self) -> bool {
        self.dispatch(TrayCommand::Refresh(true))
    }
}

/// Registers `io.github.vpnswitcher.Control` on the session bus for the running tray daemon.
/// The returned `Connection` must be kept alive for the lifetime of the tray.
pub fn start_control_service(tx: Sender<TrayCommand>) -> Option<Connection> {
    let service = TrayControlService { tx: Mutex::new(tx) };
    zbus::blocking::connection::Builder::session()
        .ok()?
        .name(CONTROL_BUS_NAME)
        .ok()?
        .serve_at(CONTROL_OBJECT_PATH, service)
        .ok()?
        .build()
        .ok()
}

fn call_remote_no_args(method: &str) -> bool {
    let Ok(conn) = Connection::session() else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        CONTROL_BUS_NAME,
        CONTROL_OBJECT_PATH,
        CONTROL_INTERFACE,
    ) else {
        return false;
    };
    proxy.call::<_, _, bool>(method, &()).unwrap_or(false)
}

pub fn try_remote_toggle() -> bool {
    call_remote_no_args("Toggle")
}

pub fn try_remote_warp() -> bool {
    call_remote_no_args("SwitchToWarp")
}

pub fn try_remote_proton(server: Option<&str>) -> bool {
    let arg = server.map(str::trim).unwrap_or("");
    if !arg.is_empty() && !is_valid_server_name(arg) {
        return false;
    }
    let Ok(conn) = Connection::session() else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        CONTROL_BUS_NAME,
        CONTROL_OBJECT_PATH,
        CONTROL_INTERFACE,
    ) else {
        return false;
    };
    proxy
        .call::<_, _, bool>("SwitchToProton", &(arg,))
        .unwrap_or(false)
}

pub fn try_remote_disconnect() -> bool {
    call_remote_no_args("DisconnectAll")
}

pub fn try_remote_refresh() -> bool {
    call_remote_no_args("Refresh")
}
