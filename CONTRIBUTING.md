# Contributing

Thank you for your interest in contributing to `vpn-switcher`!

## Prerequisites

- Linux desktop environment with a `StatusNotifierWatcher`-compatible tray (GNOME with AppIndicator, KDE Plasma, XFCE, Cinnamon, Waybar, etc.)
- Rust toolchain (`rustfmt`, `clippy`, `cargo`)

## Local Checks

Before opening a pull request, please run:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
bash -n install.sh uninstall.sh
```

## Important Project Invariants

- **No `unsafe` or production panics**: Keep `#![forbid(unsafe_code)]` and `#![deny(clippy::unwrap_used, clippy::expect_used)]` intact in `src/lib.rs` and `src/main.rs`.
- **Snap / AppArmor compatibility**: Do **not** add `PrivateTmp=yes` or `NoNewPrivileges=yes` to `packaging/systemd/vpn-switcher.service` or the inline fallback unit in `install.sh`. On Ubuntu/AppArmor systems, those directives place the user service into `unprivileged_userns`, which blocks D-Bus calls to `snap.proton-vpn` and breaks `snap-confine`.
- **No external runtime dependencies**: Keep the binary pure Rust linking only standard C/GCC runtime libraries.
- **No personal data in tests**: Use generic placeholder names (e.g., `HomeWiFi`, `FR#185`) in test fixtures.
- **Validate untrusted input**: Validate server names, sanitize subprocess output snippets, and avoid passing user-controlled strings through a shell without proper quoting/escaping.

## License

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this repository shall be dual-licensed under **MIT OR Apache-2.0**, without any additional terms or conditions.
