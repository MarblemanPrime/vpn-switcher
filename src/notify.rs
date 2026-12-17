use std::collections::HashMap;
use zbus::zvariant::Value;

use crate::dbus::shared_session_connection;
use crate::manager::SwitchResult;
use crate::process::sanitize_output_snippet;

pub fn send_notification(summary: &str, body: &str, icon: &str) {
    let Some(conn) = shared_session_connection() else {
        return;
    };
    let clean_summary = sanitize_output_snippet(summary, 120);
    let clean_body = sanitize_output_snippet(body, 400);
    let actions: Vec<&str> = Vec::new();
    let hints: HashMap<&str, Value<'_>> = HashMap::new();
    let _ = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "VPN Switcher",
            0_u32,
            icon,
            clean_summary.as_str(),
            clean_body.as_str(),
            actions,
            hints,
            4000_i32,
        ),
    );
}

pub fn notify_switch(res: &SwitchResult) {
    if res.ok {
        match res.target {
            "warp" => send_notification("Cloudflare WARP", &res.message, "network-vpn"),
            "proton" => send_notification("ProtonVPN", &res.message, "network-vpn"),
            "disconnect" => send_notification("VPN Switcher", &res.message, "network-offline"),
            _ => {}
        }
    } else if res.target != "busy" {
        send_notification("VPN Switcher Error", &res.message, "dialog-error");
    }
}
