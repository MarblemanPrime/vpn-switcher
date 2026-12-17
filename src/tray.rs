use anyhow::{Context, Result, bail};
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Category, Icon, MenuItem, ToolTip, Tray};
use std::fs::{self, File, OpenOptions, Permissions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use crate::icons::{IconState, icon_for};
use crate::ipc::start_control_service;
use crate::manager::{ActiveVpn, VpnManager, VpnStatus};
use crate::nm::spawn_network_event_watcher;
use crate::notify::{notify_switch, send_notification};
use crate::shortcut::{
    DEFAULT_SHORTCUT, ShortcutSpec, disable_shortcut, enable_shortcut, shortcut_status,
};
use crate::state::runtime_lock_path;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    Toggle,
    SwitchToWarp,
    SwitchToProton(Option<String>),
    DisconnectAll,
    ToggleShortcut,
    Refresh(bool),
    Quit,
}

pub struct VpnTray {
    pub status: VpnStatus,
    pub shortcut_enabled: bool,
    pub shortcut_binding: String,
    tx: Sender<TrayCommand>,
}

impl VpnTray {
    pub fn new(status: VpnStatus, tx: Sender<TrayCommand>) -> Self {
        Self {
            status,
            shortcut_enabled: false,
            shortcut_binding: DEFAULT_SHORTCUT.to_string(),
            tx,
        }
    }

    pub fn with_shortcut(mut self, shortcut_enabled: bool, shortcut_binding: String) -> Self {
        self.shortcut_enabled = shortcut_enabled;
        self.shortcut_binding = shortcut_binding;
        self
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
            activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Refresh(true))),
            ..Default::default()
        }));
        items.push(MenuItem::Checkmark(CheckmarkItem {
            label: format!("Shortcut: {}", self.shortcut_binding),
            checked: self.shortcut_enabled,
            enabled: !busy,
            activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::ToggleShortcut)),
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
            let _ = fs::set_permissions(parent, Permissions::from_mode(0o700));
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("failed to open lock file {}", path.display()))?;
        if file.try_lock().is_err() {
            bail!("vpn-switcher tray is already running.");
        }
        Ok(Self { _file: file })
    }
}

fn update_tray_if_changed(
    handle: &ksni::blocking::Handle<VpnTray>,
    last_status: &Mutex<VpnStatus>,
    next_status: VpnStatus,
) {
    let mut changed = true;
    if let Ok(mut guard) = last_status.lock() {
        if *guard == next_status {
            changed = false;
        } else {
            *guard = next_status.clone();
        }
    }
    if changed {
        let _ = handle.update(|tray: &mut VpnTray| {
            tray.status = next_status;
        });
    }
}

fn resolve_initial_shortcut(manager: &VpnManager) -> (bool, String) {
    let sc = shortcut_status();
    let stored = manager.state_store().load().shortcut_binding;
    let binding = sc
        .binding
        .or(stored)
        .unwrap_or_else(|| DEFAULT_SHORTCUT.to_string());
    (sc.enabled, binding)
}

pub fn run_tray(manager: Arc<VpnManager>, poll_interval_secs: u64) -> Result<()> {
    let _lock = InstanceLock::acquire()?;
    let (tx, rx) = mpsc::channel::<TrayCommand>();

    let initial_status = manager.get_status();
    let (sc_enabled, sc_binding) = resolve_initial_shortcut(&manager);
    let shortcut_state = Arc::new(Mutex::new((sc_enabled, sc_binding.clone())));
    let last_status = Arc::new(Mutex::new(initial_status.clone()));
    let tray = VpnTray::new(initial_status, tx.clone()).with_shortcut(sc_enabled, sc_binding);
    let handle = tray
        .assume_sni_available(true)
        .spawn()
        .context("failed to register StatusNotifierItem tray service")?;

    let handle_cb = handle.clone();
    let last_cb = Arc::clone(&last_status);
    manager.set_on_status_change(Arc::new(move |status| {
        update_tray_if_changed(&handle_cb, &last_cb, status);
    }));

    let mgr_sync = Arc::clone(&manager);
    thread::spawn(move || {
        mgr_sync.sync_proton_gui();
    });

    let _control_conn = start_control_service(tx.clone());

    let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
    let stop_sig = Arc::clone(&stop_signal);
    let tx_sig = tx.clone();
    let _ = ctrlc::set_handler(move || {
        let (lock, cvar) = &*stop_sig;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cvar.notify_all();
        }
        let _ = tx_sig.send(TrayCommand::Quit);
    });

    let poll_secs = poll_interval_secs.max(1);
    let stop_poll = Arc::clone(&stop_signal);
    let busy = Arc::new(AtomicBool::new(false));
    let busy_net = Arc::clone(&busy);
    let tx_net = tx.clone();
    spawn_network_event_watcher(Arc::clone(&stop_signal), move || {
        if !busy_net.load(Ordering::SeqCst) {
            let _ = tx_net.send(TrayCommand::Refresh(false));
        }
    });

    let busy_poll = Arc::clone(&busy);
    let tx_poll = tx;
    let poll_thread = thread::spawn(move || {
        let (lock, cvar) = &*stop_poll;
        let interval = Duration::from_secs(poll_secs);
        let Ok(mut stopped) = lock.lock() else {
            return;
        };
        while !*stopped {
            let (next_guard, _timeout) = match cvar.wait_timeout(stopped, interval) {
                Ok(res) => res,
                Err(_) => return,
            };
            stopped = next_guard;
            if *stopped {
                return;
            }
            if !busy_poll.load(Ordering::SeqCst) {
                let _ = tx_poll.send(TrayCommand::Refresh(false));
            }
        }
    });

    let mut active_worker: Option<thread::JoinHandle<()>> = None;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            TrayCommand::Toggle
            | TrayCommand::SwitchToWarp
            | TrayCommand::SwitchToProton(_)
            | TrayCommand::DisconnectAll => {
                if busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    continue;
                }
                if let Some(prev) = active_worker.take() {
                    let _ = prev.join();
                }
                let mgr = Arc::clone(&manager);
                let busy_flag = Arc::clone(&busy);
                active_worker = Some(thread::spawn(move || {
                    let res = match cmd {
                        TrayCommand::Toggle => mgr.toggle(),
                        TrayCommand::SwitchToWarp => mgr.switch_to_warp(),
                        TrayCommand::SwitchToProton(srv) => mgr.switch_to_proton(srv.as_deref()),
                        TrayCommand::DisconnectAll => mgr.disconnect_all(),
                        _ => unreachable!(),
                    };
                    busy_flag.store(false, Ordering::SeqCst);
                    notify_switch(&res);
                }));
            }
            TrayCommand::ToggleShortcut => {
                if busy
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    continue;
                }
                if let Some(prev) = active_worker.take() {
                    let _ = prev.join();
                }
                let mgr = Arc::clone(&manager);
                let busy_flag = Arc::clone(&busy);
                let handle_sc = handle.clone();
                let sc_state = Arc::clone(&shortcut_state);
                active_worker = Some(thread::spawn(move || {
                    let (currently_enabled, current_binding) = sc_state
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or((false, DEFAULT_SHORTCUT.to_string()));
                    if currently_enabled {
                        match disable_shortcut() {
                            Ok(_) => {
                                if let Ok(mut g) = sc_state.lock() {
                                    g.0 = false;
                                }
                                let _ = handle_sc.update(|t: &mut VpnTray| {
                                    t.shortcut_enabled = false;
                                });
                                send_notification(
                                    "VPN Switcher",
                                    &format!("Disabled shortcut ({current_binding})."),
                                    "input-keyboard",
                                );
                            }
                            Err(err) => {
                                send_notification(
                                    "VPN Switcher Shortcut Error",
                                    &err,
                                    "dialog-error",
                                );
                            }
                        }
                    } else {
                        let spec = ShortcutSpec::parse(&current_binding)
                            .or_else(|_| ShortcutSpec::parse(DEFAULT_SHORTCUT))
                            .expect("DEFAULT_SHORTCUT must always parse");
                        match enable_shortcut(&spec) {
                            Ok(st) => {
                                let disp = st.binding.unwrap_or_else(|| spec.to_display());
                                let _ = mgr.state_store().set_shortcut_binding(Some(&disp));
                                if let Ok(mut g) = sc_state.lock() {
                                    *g = (true, disp.clone());
                                }
                                let disp_ui = disp.clone();
                                let _ = handle_sc.update(|t: &mut VpnTray| {
                                    t.shortcut_enabled = true;
                                    t.shortcut_binding = disp_ui;
                                });
                                send_notification(
                                    "VPN Switcher",
                                    &format!("Shortcut {disp} enabled."),
                                    "input-keyboard",
                                );
                            }
                            Err(err) => {
                                send_notification(
                                    "VPN Switcher Shortcut Error",
                                    &err,
                                    "dialog-error",
                                );
                            }
                        }
                    }
                    busy_flag.store(false, Ordering::SeqCst);
                }));
            }
            TrayCommand::Refresh(manual) => {
                if busy.load(Ordering::SeqCst) {
                    continue;
                }
                let status = manager.get_status();
                update_tray_if_changed(&handle, &last_status, status);
                if manual {
                    let (sc_en, sc_bind) = resolve_initial_shortcut(&manager);
                    let mut changed = false;
                    if let Ok(mut g) = shortcut_state.lock()
                        && *g != (sc_en, sc_bind.clone())
                    {
                        *g = (sc_en, sc_bind.clone());
                        changed = true;
                    }
                    if changed {
                        let _ = handle.update(|t: &mut VpnTray| {
                            t.shortcut_enabled = sc_en;
                            t.shortcut_binding = sc_bind;
                        });
                    }
                }
            }
            TrayCommand::Quit => {
                let (lock, cvar) = &*stop_signal;
                if let Ok(mut stopped) = lock.lock() {
                    *stopped = true;
                    cvar.notify_all();
                }
                break;
            }
        }
    }

    let (lock, cvar) = &*stop_signal;
    if let Ok(mut stopped) = lock.lock() {
        *stopped = true;
        cvar.notify_all();
    }
    let _ = poll_thread.join();
    if let Some(worker) = active_worker {
        let _ = worker.join();
    }
    handle.shutdown().wait();
    Ok(())
}
