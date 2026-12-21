# Changelog

All notable changes to `vpn-switcher` are documented in this file.

## [Unreleased]

- Added Lean 4 formal verification proofs (`formal/`) covering state normalization/validation, manager mutual exclusion & round-trip memory, shortcut parsing/round-trips & GVariant preservation, trailing-edge event coalescing, output sanitization, and NetworkManager/sentinel parsers (zero `sorry`, zero custom axioms).
- Fixed a bug uncovered by formal verification in `SwitcherState::normalized` (`src/state.rs`) where `truncate(MAX_RECENT_SERVERS)` could drop `last_proton_server` when it appeared at index `>= 5`, violating both membership and idempotence; added regression test.
- Added `lean-proofs` job to CI (`.github/workflows/ci.yml`).
- Dual-licensed under `MIT OR Apache-2.0` (`LICENSE-MIT` and `LICENSE-APACHE`).
- Polished `README.md` with badges, public one-command install, compatibility table, and security/resource summary.
- Added `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`, and GitHub issue templates.
- Replaced local Wi-Fi fixture name in integration tests with `HomeWiFi`.

## [0.3.3] - 2026-12-21

- Removed desktop notifications completely (`src/notify.rs` and `--notify` CLI flags).
- Errors now log to stderr instead of emitting desktop notifications.
- Updated global shortcut command to invoke `vpn-switcher toggle`.

## [0.3.2] - 2026-12-17

- Enforced `#![deny(clippy::unwrap_used, clippy::expect_used)]` across the production crate.
- Added shared, self-healing, timeout-bounded D-Bus connections (`src/dbus.rs`) and eliminated `zbus::Proxy` property-cache churn.
- Switched tray IPC to a bounded `sync_channel(32)` and coalesced NetworkManager events on the trailing edge (300 ms settle / 1 s max hold).
- Hardened subprocess timeout handling against grandchild pipe deadlocks and added ANSI/control-char output sanitization.
- Hardened state/lock files against symlinks and FIFOs, added cross-process state locking, and fixed `toggle()` double-status probing.
- Hardened `install.sh` (HTTPS/TLS 1.2 enforcement, anchored release URLs, strict SHA-256 verification, tar traversal checks, isolated extraction, atomic writes, UID-scoped `pkill`), `uninstall.sh`, systemd unit (`LimitCORE=0`, `TasksMax=64`, start limits), and GitHub Actions permissions/deterministic tarballs.

## [0.3.1] - 2026-12-17

- Removed `PrivateTmp=yes` from `vpn-switcher.service` and `install.sh` inline fallback unit to fix Ubuntu AppArmor `unprivileged_userns` blocking D-Bus IPC to `snap.proton-vpn` and breaking `snap-confine`.

## [0.3.0] - 2026-12-17

- Added event-driven NetworkManager D-Bus monitoring (`src/nm.rs`) and session D-Bus tray IPC (`io.github.vpnswitcher.Control`, `src/ipc.rs`).
- Added ProtonVPN GUI auto-sync (`vpn-switcher sync`) after external API connections.
- Added `rustsec/audit-check@v2` CI job and installer hardening.

## [0.2.0] - 2026-12-17

- Added zero-interaction one-command installer (`install.sh`) and GitHub Release workflow for `x86_64` and `aarch64`.
- Added optional cross-desktop global keyboard shortcut support (default `Super+Ctrl+S`).

## [0.1.0] - 2026-12-17

- Initial pure-Rust implementation with `#![forbid(unsafe_code)]`, `ksni` system tray, Cloudflare WARP & cross-distro ProtonVPN auto-detection, last-server memory, `PKGBUILD`, and Nix flake.
