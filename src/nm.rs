use futures_core::Stream;
use std::collections::HashMap;
use std::future::poll_fn;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use zbus::proxy::CacheProperties;
use zbus::{OwnedObjectPath, OwnedVariant, block_on};

use crate::dbus::shared_system_connection;

const NM_BUS: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_IFACE: &str = "org.freedesktop.NetworkManager";
const NM_ACTIVE_CONN_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const DBUS_PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const NM_ACTIVE_STATE_ACTIVATED: u32 = 2;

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

/// Queries NetworkManager over the system D-Bus with zero subprocess spawns
/// and zero `Proxy` property-cache churn.
///
/// Returns:
/// - `Some(Some(server))` when ProtonVPN is active
/// - `Some(None)` when NetworkManager D-Bus succeeded and ProtonVPN is not active
/// - `None` when NetworkManager / system D-Bus is unavailable (caller should fall back)
pub fn active_proton_server_via_dbus() -> Option<Option<String>> {
    let conn = shared_system_connection()?;
    let reply = block_on(conn.call_method(
        Some(NM_BUS),
        NM_PATH,
        Some(DBUS_PROPS_IFACE),
        "Get",
        &(NM_IFACE, "ActiveConnections"),
    ))
    .ok()?;
    let active_val: OwnedVariant = reply.body().deserialize().ok()?;
    let active_paths: Vec<OwnedObjectPath> = active_val.try_into().ok()?;

    for path in active_paths {
        let Ok(props_msg) = block_on(conn.call_method(
            Some(NM_BUS),
            path.as_str(),
            Some(DBUS_PROPS_IFACE),
            "GetAll",
            &(NM_ACTIVE_CONN_IFACE,),
        )) else {
            continue;
        };
        let Ok(props) = props_msg
            .body()
            .deserialize::<HashMap<String, OwnedVariant>>()
        else {
            continue;
        };
        let state = props
            .get("State")
            .and_then(|v| v.downcast_ref::<u32>().ok())
            .unwrap_or(0);
        if state != NM_ACTIVE_STATE_ACTIVATED {
            continue;
        }
        if let Some(id) = props.get("Id").and_then(|v| v.downcast_ref::<&str>().ok())
            && let Some(server) = parse_nm_active_connection_id(id)
        {
            return Some(Some(server));
        }
    }

    if Path::new("/sys/class/net/proton0").exists() {
        Some(Some("ProtonVPN".to_string()))
    } else {
        Some(None)
    }
}

/// Spawns a detached background watcher subscribed to NetworkManager `PropertiesChanged`
/// signals on the shared system bus. Immediately forwards relevant events to `on_change`
/// so a trailing-edge scheduler can coalesce bursts without dropping late `ACTIVATED` states.
pub fn spawn_network_event_watcher<F>(stop: Arc<AtomicBool>, on_change: F)
where
    F: Fn() + Send + 'static,
{
    thread::spawn(move || {
        let Some(conn) = shared_system_connection() else {
            return;
        };
        block_on(async move {
            let Ok(props_proxy) = zbus::fdo::PropertiesProxy::builder(&conn)
                .destination(NM_BUS)
                .path(NM_PATH)
                .cache_properties(CacheProperties::No)
                .build()
                .await
            else {
                return;
            };
            let Ok(mut signals) = props_proxy.receive_properties_changed().await else {
                return;
            };

            while let Some(sig) = poll_fn(|cx| Pin::new(&mut signals).poll_next(cx)).await {
                if stop.load(Ordering::SeqCst) {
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
                if relevant {
                    on_change();
                }
            }
        });
    });
}
