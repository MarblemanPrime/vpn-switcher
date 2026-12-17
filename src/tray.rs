use anyhow::{Context, Result, bail};
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Category, Icon, MenuItem, ToolTip, Tray};
use std::fs::{self, File, OpenOptions};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use crate::icons::{IconState, icon_for};
use crate::manager::{ActiveVpn, SwitchResult, VpnManager, VpnStatus};
use crate::notify::send_notification;
use crate::state::runtime_lock_path;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    Toggle,
    SwitchToWarp,
    SwitchToProton(Option<String>),
    DisconnectAll,
    Refresh,
    Quit,
}

pub struct VpnTray {
    pub status: VpnStatus,
    tx: Sender<TrayCommand>,
}

impl VpnTray {
    pub fn new(status: VpnStatus, tx: Sender<TrayCommand>) -> Self {
        Self { status, tx }
    }

    fn send(&self, cmd: TrayCommand) {
        let _ = self.tx.send(cmd);
    }
}

pub fn resolve_visuals(status: &VpnStatus) -> (IconState, String, String) {
    if status.switching {
        let msg = if status.switching_message.is_empty() {
            "Switching VPN...".to_string()
        } else {
            status.switching_message.clone()
        };
        return (IconState::Switching, format!("VPN Switcher: {msg}"), msg);
    }

    let last_lbl = status.last_proton_server.as_deref().unwrap_or("Fastest");
    match status.active_vpn {
        ActiveVpn::Warp => (
            IconState::Warp,
            "VPN Switcher: WARP".to_string(),
            format!("Cloudflare WARP connected (last ProtonVPN: {last_lbl})"),
        ),
        ActiveVpn::Proton => {
            let srv = status.proton_server.as_deref().unwrap_or(last_lbl);
            (
                IconState::Proton,
                format!("VPN Switcher: ProtonVPN ({srv})"),
                format!("ProtonVPN connected ({srv})"),
            )
        }
        ActiveVpn::Both => {
            let srv = status.proton_server.as_deref().unwrap_or("Connected");
            (
                IconState::Both,
                "VPN Switcher: WARP + ProtonVPN".to_string(),
                format!("WARP and ProtonVPN ({srv}) both active"),
            )
        }
        ActiveVpn::None => (
            IconState::Off,
            "VPN Switcher: Disconnected".to_string(),
            format!("Disconnected (last ProtonVPN: {last_lbl})"),
        ),
    }
}

impl Tray for VpnTray {
    fn id(&self) -> String {
        "vpn-switcher".to_string()
    }

    fn title(&self) -> String {
        resolve_visuals(&self.status).1
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let (icon_state, _, _) = resolve_visuals(&self.status);
        vec![icon_for(icon_state)]
    }

    fn tool_tip(&self) -> ToolTip {
        let (_, title, description) = resolve_visuals(&self.status);
        ToolTip {
            title,
            description,
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::Toggle);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::Toggle);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let busy = self.status.switching;
        let last_server = self.status.last_proton_server.as_deref();
        let proton_target_label = last_server.unwrap_or("Fastest");

        let status_line = if busy {
            if self.status.switching_message.is_empty() {
                "Switching VPN...".to_string()
            } else {
                self.status.switching_message.clone()
            }
        } else {
            match self.status.active_vpn {
                ActiveVpn::Warp => "Status: Cloudflare WARP active".to_string(),
                ActiveVpn::Proton => {
                    let srv = self
                        .status
                        .proton_server
                        .as_deref()
                        .unwrap_or(proton_target_label);
                    format!("Status: ProtonVPN ({srv}) active")
                }
                ActiveVpn::Both => {
                    let srv = self
                        .status
                        .proton_server
                        .as_deref()
                        .unwrap_or(proton_target_label);
                    format!("Status: WARP + ProtonVPN ({srv}) active")
                }
                ActiveVpn::None => "Status: Disconnected".to_string(),
            }
        };

        let (quick_label, quick_cmd) = match self.status.active_vpn {
            ActiveVpn::Warp | ActiveVpn::Both => (
                format!("⇄ Switch to ProtonVPN ({proton_target_label})"),
                TrayCommand::SwitchToProton(None),
            ),
            ActiveVpn::Proton => (
                "⇄ Switch to Cloudflare WARP".to_string(),
                TrayCommand::SwitchToWarp,
            ),
            ActiveVpn::None => {
                if let Some(last) = last_server {
                    (
                        format!("⇄ Connect ProtonVPN ({last})"),
                        TrayCommand::SwitchToProton(Some(last.to_string())),
                    )
                } else {
                    (
                        "⇄ Connect Cloudflare WARP".to_string(),
                        TrayCommand::SwitchToWarp,
                    )
                }
            }
        };

        let warp_checked = self.status.warp_state.is_active();
        let proton_checked = self.status.proton_state == "connected";
        let proton_display = self
            .status
            .proton_server
            .as_deref()
            .unwrap_or(proton_target_label);

        let mut items: Vec<MenuItem<Self>> = vec![
            MenuItem::Standard(StandardItem {
                label: status_line,
                enabled: false,
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: quick_label,
                enabled: !busy,
                activate: Box::new(move |tray: &mut Self| tray.send(quick_cmd.clone())),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Checkmark(CheckmarkItem {
                label: "Cloudflare WARP".to_string(),
                checked: warp_checked,
                enabled: !busy,
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::SwitchToWarp)),
                ..Default::default()
            }),
            MenuItem::Checkmark(CheckmarkItem {
                label: format!("ProtonVPN ({proton_display})"),
                checked: proton_checked,
                enabled: !busy,
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::SwitchToProton(None))),
                ..Default::default()
            }),
        ];

        if self.status.recent_proton_servers.len() > 1 {
            let sub_items = self
                .status
                .recent_proton_servers
                .iter()
                .map(|srv| {
                    let is_active = proton_checked
                        && self.status.proton_server.as_deref() == Some(srv.as_str());
                    let label = if is_active {
                        format!("{srv} (active)")
                    } else {
                        srv.clone()
                    };
                    let srv_clone = srv.clone();
                    MenuItem::Standard(StandardItem {
                        label,
                        enabled: !busy,
                        activate: Box::new(move |tray: &mut Self| {
                            tray.send(TrayCommand::SwitchToProton(Some(srv_clone.clone())));
                        }),
                        ..Default::default()
                    })
                })
                .collect();

            items.push(MenuItem::SubMenu(SubMenu {
                label: "Recent ProtonVPN".to_string(),
                submenu: sub_items,
                ..Default::default()
            }));
        }

        items.push(MenuItem::Separator);
        items.push(MenuItem::Standard(StandardItem {
            label: "Disconnect All".to_string(),
            enabled: !busy && self.status.active_vpn != ActiveVpn::None,
            activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::DisconnectAll)),
            ..Default::default()
        }));
        items.push(MenuItem::Standard(StandardItem {
            label: "Refresh Status".to_string(),
            enabled: !busy,
            activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Refresh)),
            ..Default::default()
        }));
        items.push(MenuItem::Separator);
        items.push(MenuItem::Standard(StandardItem {
            label: "Quit".to_string(),
            enabled: true,
            activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Quit)),
            ..Default::default()
        }));

        items
    }
}

struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    fn acquire() -> Result<Self> {
        let path = runtime_lock_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("failed to open lock file {}", path.display()))?;
        if file.try_lock().is_err() {
            bail!("vpn-switcher tray is already running.");
        }
        Ok(Self { _file: file })
    }
}

pub fn run_tray(manager: Arc<VpnManager>, poll_interval_secs: u64) -> Result<()> {
    let _lock = InstanceLock::acquire()?;
    let (tx, rx) = mpsc::channel::<TrayCommand>();

    let initial_status = manager.get_status();
    let tray = VpnTray::new(initial_status, tx.clone());
    let handle = tray
        .assume_sni_available(true)
        .spawn()
        .context("failed to register StatusNotifierItem tray service")?;

    let handle_cb = handle.clone();
    manager.set_on_status_change(Arc::new(move |status| {
        let _ = handle_cb.update(|tray: &mut VpnTray| {
            tray.status = status;
        });
    }));

    let stop = Arc::new(AtomicBool::new(false));
    let stop_sig = Arc::clone(&stop);
    let tx_sig = tx.clone();
    let _ = ctrlc::set_handler(move || {
        stop_sig.store(true, Ordering::SeqCst);
        let _ = tx_sig.send(TrayCommand::Quit);
    });

    let poll_secs = poll_interval_secs.max(1);
    let stop_poll = Arc::clone(&stop);
    let tx_poll = tx;
    let poll_thread = thread::spawn(move || {
        let step = Duration::from_millis(250);
        let steps = (poll_secs * 1000) / 250;
        while !stop_poll.load(Ordering::SeqCst) {
            for _ in 0..steps {
                if stop_poll.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(step);
            }
            if !stop_poll.load(Ordering::SeqCst) {
                let _ = tx_poll.send(TrayCommand::Refresh);
            }
        }
    });

    while let Ok(cmd) = rx.recv() {
        match cmd {
            TrayCommand::Toggle => {
                let res = manager.toggle();
                notify_switch(&res);
            }
            TrayCommand::SwitchToWarp => {
                let res = manager.switch_to_warp();
                notify_switch(&res);
            }
            TrayCommand::SwitchToProton(srv) => {
                let res = manager.switch_to_proton(srv.as_deref());
                notify_switch(&res);
            }
            TrayCommand::DisconnectAll => {
                let res = manager.disconnect_all();
                notify_switch(&res);
            }
            TrayCommand::Refresh => {
                let status = manager.get_status();
                let _ = handle.update(|tray: &mut VpnTray| {
                    tray.status = status;
                });
            }
            TrayCommand::Quit => {
                stop.store(true, Ordering::SeqCst);
                break;
            }
        }
    }

    stop.store(true, Ordering::SeqCst);
    let _ = poll_thread.join();
    handle.shutdown().wait();
    Ok(())
}

fn notify_switch(res: &SwitchResult) {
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
