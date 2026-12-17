use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::Connection;
use zbus::zvariant::OwnedObjectPath;

const NM_BUS: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_IFACE: &str = "org.freedesktop.NetworkManager";
const NM_ACTIVE_CONN_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const NM_DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_ACTIVE_STATE_ACTIVATED: u32 = 2;

static SYSTEM_CONN: OnceLock<Option<Connection>> = OnceLock::new();

pub fn parse_nm_active_connection_id(id: &str) -> Option<String> {
    id.strip_prefix("ProtonVPN ").map(|rest| {
        let trimmed = rest.trim();
        if trimmed.is_empty() {
            "ProtonVPN".to_string()
        } else {
            trimmed.to_string()
        }
    })
}

/// Queries NetworkManager over the system D-Bus with zero subprocess spawns.
///
/// Returns:
/// - `Some(Some(server))` when ProtonVPN is active
/// - `Some(None)` when NetworkManager D-Bus succeeded and ProtonVPN is not active
/// - `None` when NetworkManager / system D-Bus is unavailable (caller should fall back)
pub fn active_proton_server_via_dbus() -> Option<Option<String>> {
    let conn = SYSTEM_CONN
        .get_or_init(|| Connection::system().ok())
        .as_ref()?;
    let nm_proxy = zbus::blocking::Proxy::new(conn, NM_BUS, NM_PATH, NM_IFACE).ok()?;
    let active_paths: Vec<OwnedObjectPath> = nm_proxy.get_property("ActiveConnections").ok()?;

    let mut matched_proton0 = false;
    for path in active_paths {
        let Ok(conn_proxy) =
            zbus::blocking::Proxy::new(conn, NM_BUS, path.as_str(), NM_ACTIVE_CONN_IFACE)
        else {
            continue;
        };
        let state: u32 = conn_proxy.get_property("State").unwrap_or(0);
        if state != NM_ACTIVE_STATE_ACTIVATED {
            continue;
        }
        if let Ok(id) = conn_proxy.get_property::<String>("Id")
            && let Some(server) = parse_nm_active_connection_id(&id)
        {
            return Some(Some(server));
        }
        if let Ok(devices) = conn_proxy.get_property::<Vec<OwnedObjectPath>>("Devices") {
            for dev_path in devices {
                if let Ok(dev_proxy) =
                    zbus::blocking::Proxy::new(conn, NM_BUS, dev_path.as_str(), NM_DEVICE_IFACE)
                    && let Ok(iface) = dev_proxy.get_property::<String>("Interface")
                    && iface == "proton0"
                {
                    matched_proton0 = true;
                }
            }
        }
    }

    if matched_proton0 {
        Some(Some("ProtonVPN".to_string()))
    } else {
        Some(None)
    }
}

/// Spawns a detached background watcher subscribed to NetworkManager `PropertiesChanged`
/// signals on the system bus. Debounces signal bursts by 250ms before firing `on_change`.
pub fn spawn_network_event_watcher<F>(stop: Arc<(Mutex<bool>, Condvar)>, on_change: F)
where
    F: Fn() + Send + 'static,
{
    thread::spawn(move || {
        let Ok(conn) = Connection::system() else {
            return;
        };
        let Ok(props_proxy) = zbus::blocking::fdo::PropertiesProxy::builder(&conn)
            .destination(NM_BUS)
            .and_then(|b| b.path(NM_PATH))
            .and_then(|b| b.build())
        else {
            return;
        };
        let Ok(signals) = props_proxy.receive_properties_changed() else {
            return;
        };

        let debounce = Duration::from_millis(250);
        let mut last_fired: Option<Instant> = None;

        for sig in signals {
            if stop.0.lock().is_ok_and(|g| *g) {
                return;
            }
            let relevant = sig.args().is_ok_and(|args| {
                let changed = args.changed_properties();
                changed.contains_key("ActiveConnections")
                    || changed.contains_key("Devices")
                    || changed.contains_key("AllDevices")
                    || changed.contains_key("PrimaryConnection")
                    || changed.contains_key("State")
            });
            if !relevant {
                continue;
            }

            let now = Instant::now();
            if let Some(prev) = last_fired
                && now.duration_since(prev) < debounce
            {
                continue;
            }
            last_fired = Some(now);
            thread::sleep(Duration::from_millis(120));
            if stop.0.lock().is_ok_and(|g| *g) {
                return;
            }
            on_change();
        }
    });
}
