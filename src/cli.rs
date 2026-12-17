use anyhow::Result;
use clap::{Parser, Subcommand};
use std::process::ExitCode;
use std::sync::Arc;

use crate::ipc::{
    try_remote_disconnect, try_remote_proton, try_remote_refresh, try_remote_toggle,
    try_remote_warp,
};
use crate::manager::{SwitchResult, VpnManager};
use crate::notify::{notify_switch, send_notification};
use crate::shortcut::{
    DEFAULT_SHORTCUT, ShortcutSpec, disable_shortcut, enable_shortcut, shortcut_status,
};
use crate::state::{StateStore, is_valid_server_name};
use crate::tray::run_tray;

pub const DEFAULT_POLL_INTERVAL_SECS: u64 = 60;

#[derive(Debug, Parser)]
#[command(
    name = "vpn-switcher",
    version,
    about = "Cross-distro system tray and CLI selector between Cloudflare WARP and ProtonVPN."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run the system tray selector (default).
    Tray {
        /// Fallback status polling interval in seconds (events trigger immediate refreshes).
        #[arg(long, default_value_t = DEFAULT_POLL_INTERVAL_SECS)]
        poll_interval: u64,
    },
    /// Show current VPN status.
    Status {
        /// Output status as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Switch between Cloudflare WARP and your last ProtonVPN server.
    Toggle {
        /// Send a desktop notification (and delegate to running tray daemon when available).
        #[arg(long)]
        notify: bool,
    },
    /// Switch to Cloudflare WARP.
    Warp {
        /// Send a desktop notification (and delegate to running tray daemon when available).
        #[arg(long)]
        notify: bool,
    },
    /// Switch to ProtonVPN (last server or specified server/country).
    Proton {
        /// Optional server name (e.g. FR#197) or 2-letter country code.
        server: Option<String>,
        /// Send a desktop notification (and delegate to running tray daemon when available).
        #[arg(long)]
        notify: bool,
    },
    /// Disconnect both Cloudflare WARP and ProtonVPN.
    Disconnect {
        /// Send a desktop notification (and delegate to running tray daemon when available).
        #[arg(long)]
        notify: bool,
    },
    /// Configure an optional global desktop keyboard shortcut for toggling VPNs.
    Shortcut {
        #[command(subcommand)]
        action: ShortcutCommand,
    },
    /// Show auto-detected ProtonVPN installation backend on this Linux system.
    Detect,
    /// Re-sync a desynchronized ProtonVPN GUI app with an already-active tunnel.
    Sync,
}

#[derive(Debug, Subcommand)]
pub enum ShortcutCommand {
    /// Enable the global toggle shortcut (default: Super+Ctrl+S).
    Enable {
        /// Key combination (e.g. Super+Ctrl+S, Ctrl+Alt+V).
        #[arg(default_value = DEFAULT_SHORTCUT)]
        binding: String,
    },
    /// Disable the global toggle shortcut.
    Disable,
    /// Show current global shortcut status.
    Status {
        /// Output shortcut status as JSON.
        #[arg(long)]
        json: bool,
    },
}

fn print_result(result: SwitchResult, notify: bool) -> ExitCode {
    if notify {
        notify_switch(&result);
    }
    let _ = try_remote_refresh();
    if result.ok {
        println!("{}", result.message);
        ExitCode::SUCCESS
    } else {
        eprintln!("{}", result.message);
        ExitCode::from(1)
    }
}

pub fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let command = cli.command.unwrap_or(Commands::Tray {
        poll_interval: DEFAULT_POLL_INTERVAL_SECS,
    });

    match command {
        Commands::Tray { poll_interval } => {
            let manager = Arc::new(VpnManager::default());
            if let Err(err) = run_tray(manager, poll_interval) {
                eprintln!("{err:#}");
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Status { json } => {
            let manager = VpnManager::default();
            let status = manager.get_status();
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                let proton_lbl = status.proton_server.as_deref().unwrap_or("none");
                let last_lbl = status.last_proton_server.as_deref().unwrap_or("none");
                println!("Active:           {:?}", status.active_vpn);
                println!("Cloudflare WARP:  {}", status.warp_state.as_str());
                println!("ProtonVPN:        {} ({proton_lbl})", status.proton_state);
                println!("Last ProtonVPN:   {last_lbl}");
                println!("Proton backend:   {}", manager.detect_proton_install_kind());
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Toggle { notify } => {
            if notify && try_remote_toggle() {
                return Ok(ExitCode::SUCCESS);
            }
            if notify {
                send_notification("VPN Switcher", "Switching VPN connection...", "network-vpn");
            }
            Ok(print_result(VpnManager::default().toggle(), notify))
        }
        Commands::Warp { notify } => {
            if notify && try_remote_warp() {
                return Ok(ExitCode::SUCCESS);
            }
            if notify {
                send_notification(
                    "VPN Switcher",
                    "Switching to Cloudflare WARP...",
                    "network-vpn",
                );
            }
            Ok(print_result(VpnManager::default().switch_to_warp(), notify))
        }
        Commands::Proton { server, notify } => {
            if let Some(ref raw) = server {
                let trimmed = raw.trim();
                if !trimmed.is_empty() && !is_valid_server_name(trimmed) {
                    let msg = format!("Invalid ProtonVPN server name: {trimmed}");
                    if notify {
                        send_notification("VPN Switcher Error", &msg, "dialog-error");
                    }
                    eprintln!("{msg}");
                    return Ok(ExitCode::from(1));
                }
            }
            if notify && try_remote_proton(server.as_deref()) {
                return Ok(ExitCode::SUCCESS);
            }
            if notify {
                send_notification("VPN Switcher", "Switching to ProtonVPN...", "network-vpn");
            }
            Ok(print_result(
                VpnManager::default().switch_to_proton(server.as_deref()),
                notify,
            ))
        }
        Commands::Disconnect { notify } => {
            if notify && try_remote_disconnect() {
                return Ok(ExitCode::SUCCESS);
            }
            Ok(print_result(VpnManager::default().disconnect_all(), notify))
        }
        Commands::Shortcut { action } => handle_shortcut_command(action),
        Commands::Detect => {
            let manager = VpnManager::default();
            println!(
                "ProtonVPN backend: {}",
                manager.detect_proton_install_kind()
            );
            Ok(ExitCode::SUCCESS)
        }
        Commands::Sync => {
            let manager = VpnManager::default();
            if manager.sync_proton_gui() {
                println!("Synced ProtonVPN GUI with active tunnel.");
            } else {
                println!("ProtonVPN GUI already in sync (or not running).");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn handle_shortcut_command(action: ShortcutCommand) -> Result<ExitCode> {
    match action {
        ShortcutCommand::Enable { binding } => {
            let spec = match ShortcutSpec::parse(&binding) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("{err}");
                    return Ok(ExitCode::from(1));
                }
            };
            match enable_shortcut(&spec) {
                Ok(st) => {
                    let disp = st.binding.as_deref().unwrap_or(DEFAULT_SHORTCUT);
                    let _ = StateStore::default().set_shortcut_binding(Some(disp));
                    let _ = try_remote_refresh();
                    println!(
                        "Enabled global shortcut {} ({}) -> {}",
                        disp,
                        st.backend.as_str(),
                        st.command
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(err) => {
                    eprintln!("{err}");
                    Ok(ExitCode::from(1))
                }
            }
        }
        ShortcutCommand::Disable => match disable_shortcut() {
            Ok(st) => {
                let _ = try_remote_refresh();
                println!("Disabled global shortcut ({}).", st.backend.as_str());
                Ok(ExitCode::SUCCESS)
            }
            Err(err) => {
                eprintln!("{err}");
                Ok(ExitCode::from(1))
            }
        },
        ShortcutCommand::Status { json } => {
            let st = shortcut_status();
            if json {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                println!("Enabled:  {}", st.enabled);
                println!("Binding:  {}", st.binding.as_deref().unwrap_or("none"));
                println!("Backend:  {}", st.backend.as_str());
                println!("Command:  {}", st.command);
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
