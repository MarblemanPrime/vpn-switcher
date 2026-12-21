---
name: Bug report
about: Report a bug or unexpected behavior in vpn-switcher
title: ""
labels: bug
---

## Describe the Bug
A clear and concise description of what happened.

## Steps to Reproduce
1. ...
2. ...
3. ...

## Environment
- **Version** (`vpn-switcher --version`):
- **Linux distro & version**:
- **Desktop environment / session** (e.g., GNOME Wayland, KDE X11, Sway):
- **ProtonVPN backend** (`vpn-switcher detect`):
- **Cloudflare WARP version** (`warp-cli --version`):

## Status & Logs
```text
# Output of: vpn-switcher status --json
```

```text
# Output of: journalctl --user -u vpn-switcher.service -n 50 --no-pager
```
