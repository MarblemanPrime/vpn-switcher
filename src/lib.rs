#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod cli;
pub mod dbus;
pub mod icons;
pub mod ipc;
pub mod manager;
pub mod nm;
pub mod notify;
pub mod process;
pub mod proton;
pub mod shortcut;
pub mod state;
pub mod tray;
pub mod warp;
