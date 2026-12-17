use std::sync::Mutex;
use std::time::Duration;
use zbus::blocking::Connection;

pub const DEFAULT_DBUS_TIMEOUT: Duration = Duration::from_secs(3);
pub const IPC_CLIENT_TIMEOUT: Duration = Duration::from_secs(2);

static SESSION_CONN: Mutex<Option<Connection>> = Mutex::new(None);
static SYSTEM_CONN: Mutex<Option<Connection>> = Mutex::new(None);

/// Registers an already-established session D-Bus connection so notifications
/// and ProtonVPN D-Bus helpers share it instead of opening duplicate sockets.
pub fn register_session_connection(conn: Connection) {
    if let Ok(mut guard) = SESSION_CONN.lock() {
        *guard = Some(conn);
    }
}

fn build_session_connection(timeout: Duration) -> Option<Connection> {
    zbus::blocking::connection::Builder::session()
        .ok()?
        .method_timeout(timeout)
        .build()
        .ok()
}

fn build_system_connection(timeout: Duration) -> Option<Connection> {
    zbus::blocking::connection::Builder::system()
        .ok()?
        .method_timeout(timeout)
        .build()
        .ok()
}

fn get_or_reconnect(
    slot: &Mutex<Option<Connection>>,
    builder: fn(Duration) -> Option<Connection>,
) -> Option<Connection> {
    if let Ok(guard) = slot.lock()
        && let Some(ref conn) = *guard
        && !conn.is_closed()
    {
        return Some(conn.clone());
    }

    let fresh = builder(DEFAULT_DBUS_TIMEOUT)?;
    if let Ok(mut guard) = slot.lock() {
        if let Some(ref existing) = *guard
            && !existing.is_closed()
        {
            return Some(existing.clone());
        }
        *guard = Some(fresh.clone());
    }
    Some(fresh)
}

/// Returns a shared, self-healing session D-Bus connection with bounded method timeouts.
pub fn shared_session_connection() -> Option<Connection> {
    get_or_reconnect(&SESSION_CONN, build_session_connection)
}

/// Returns a shared, self-healing system D-Bus connection with bounded method timeouts.
pub fn shared_system_connection() -> Option<Connection> {
    get_or_reconnect(&SYSTEM_CONN, build_system_connection)
}

/// Builds a short-timeout session connection for transient CLI IPC calls.
pub fn short_timeout_session_connection() -> Option<Connection> {
    build_session_connection(IPC_CLIENT_TIMEOUT)
}
