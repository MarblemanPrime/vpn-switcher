use std::sync::Mutex;
use std::sync::mpsc::SyncSender;
use zbus::blocking::Connection;

use crate::dbus::{
    DEFAULT_DBUS_TIMEOUT, register_session_connection, short_timeout_session_connection,
};
use crate::state::is_valid_server_name;
use crate::tray::TrayCommand;

pub const CONTROL_BUS_NAME: &str = "io.github.vpnswitcher.Control";
pub const CONTROL_OBJECT_PATH: &str = "/io/github/vpnswitcher/Control";
pub const CONTROL_INTERFACE: &str = "io.github.vpnswitcher.Control";

pub struct TrayControlService {
    tx: Mutex<SyncSender<TrayCommand>>,
}

impl TrayControlService {
    fn dispatch(&self, cmd: TrayCommand) -> bool {
        self.tx.lock().is_ok_and(|tx| tx.try_send(cmd).is_ok())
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

/// Registers `io.github.vpnswitcher.Control` on the session bus for the running tray daemon
/// and shares the connection with notification/Proton helpers.
/// The returned `Connection` must be kept alive for the lifetime of the tray.
pub fn start_control_service(tx: SyncSender<TrayCommand>) -> Option<Connection> {
    let service = TrayControlService { tx: Mutex::new(tx) };
    let conn = zbus::blocking::connection::Builder::session()
        .ok()?
        .method_timeout(DEFAULT_DBUS_TIMEOUT)
        .name(CONTROL_BUS_NAME)
        .ok()?
        .serve_at(CONTROL_OBJECT_PATH, service)
        .ok()?
        .build()
        .ok()?;
    register_session_connection(conn.clone());
    Some(conn)
}

fn call_remote_no_args(method: &str) -> bool {
    let Some(conn) = short_timeout_session_connection() else {
        return false;
    };
    let Ok(reply) = conn.call_method(
        Some(CONTROL_BUS_NAME),
        CONTROL_OBJECT_PATH,
        Some(CONTROL_INTERFACE),
        method,
        &(),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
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
    let Some(conn) = short_timeout_session_connection() else {
        return false;
    };
    let Ok(reply) = conn.call_method(
        Some(CONTROL_BUS_NAME),
        CONTROL_OBJECT_PATH,
        Some(CONTROL_INTERFACE),
        "SwitchToProton",
        &(arg,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

pub fn try_remote_disconnect() -> bool {
    call_remote_no_args("DisconnectAll")
}

pub fn try_remote_refresh() -> bool {
    call_remote_no_args("Refresh")
}
