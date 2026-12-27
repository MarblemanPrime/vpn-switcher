use std::sync::Mutex;
use std::time::Duration;
use zbus::{Connection, block_on};

pub const DEFAULT_DBUS_TIMEOUT: Duration = Duration::from_secs(3);
pub const IPC_CLIENT_TIMEOUT: Duration = Duration::from_secs(2);

static SESSION_CONN: Mutex<Option<Connection>> = Mutex::new(None);
static SYSTEM_CONN: Mutex<Option<Connection>> = Mutex::new(None);

/// Registers an already-established session D-Bus connection so ProtonVPN
/// D-Bus helpers share it instead of opening duplicate sockets.
pub fn register_session_connection(conn: Connection) {
    if let Ok(mut guard) = SESSION_CONN.lock() {
        *guard = Some(conn);
    }
}

fn build_session_connection(timeout: Duration) -> Option<Connection> {
    block_on(
        zbus::connection::Builder::session()
            .method_timeout(timeout)
            .build(),
    )
    .ok()
}

fn build_system_connection(timeout: Duration) -> Option<Connection> {
    block_on(
        zbus::connection::Builder::system()
            .method_timeout(timeout)
            .build(),
    )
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

/// Returns `true` if `bus_name` currently has an owner on the session D-Bus.
pub fn session_bus_name_has_owner(bus_name: &str) -> bool {
    let Some(conn) = shared_session_connection() else {
        return false;
    };
    let Ok(reply) = block_on(conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &(bus_name,),
    )) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

/// Returns `true` if a `StatusNotifierWatcher` service (KDE or Ayatana) is active on the session bus.
pub fn has_status_notifier_watcher() -> bool {
    session_bus_name_has_owner("org.kde.StatusNotifierWatcher")
        || session_bus_name_has_owner("org.ayatana.StatusNotifierWatcher")
}
