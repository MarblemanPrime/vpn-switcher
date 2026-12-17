use anyhow::Result;
use clap::{Parser, Subcommand};
use std::process::ExitCode;
use std::sync::Arc;

use crate::manager::{SwitchResult, VpnManager};
use crate::tray::run_tray;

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
        /// Status polling interval in seconds.
        #[arg(long, default_value_t = 3)]
        poll_interval: u64,
    },
    /// Show current VPN status.
    Status {
        /// Output status as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Switch between Cloudflare WARP and your last ProtonVPN server.
    Toggle,
    /// Switch to Cloudflare WARP.
    Warp,
    /// Switch to ProtonVPN (last server or specified server/country).
    Proton {
        /// Optional server name (e.g. FR#185) or 2-letter country code.
        server: Option<String>,
    },
    /// Disconnect both Cloudflare WARP and ProtonVPN.
    Disconnect,
    /// Show auto-detected ProtonVPN installation backend on this Linux system.
    Detect,
}

fn print_result(result: SwitchResult) -> ExitCode {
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
    let command = cli.command.unwrap_or(Commands::Tray { poll_interval: 3 });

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
        Commands::Toggle => Ok(print_result(VpnManager::default().toggle())),
        Commands::Warp => Ok(print_result(VpnManager::default().switch_to_warp())),
        Commands::Proton { server } => Ok(print_result(
            VpnManager::default().switch_to_proton(server.as_deref()),
        )),
        Commands::Disconnect => Ok(print_result(VpnManager::default().disconnect_all())),
        Commands::Detect => {
            let manager = VpnManager::default();
            println!(
                "ProtonVPN backend: {}",
                manager.detect_proton_install_kind()
            );
            Ok(ExitCode::SUCCESS)
        }
    }
}
