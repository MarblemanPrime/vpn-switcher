use std::collections::HashMap;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

pub fn send_notification(summary: &str, body: &str, icon: &str) {
    let Ok(conn) = Connection::session() else {
        return;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    ) else {
        return;
    };
    let actions: Vec<&str> = Vec::new();
    let hints: HashMap<&str, Value<'_>> = HashMap::new();
    let _ = proxy.call::<_, _, u32>(
        "Notify",
        &(
            "VPN Switcher",
            0_u32,
            icon,
            summary,
            body,
            actions,
            hints,
            4000_i32,
        ),
    );
}
