# Security Policy

## Supported Versions

| Version | Supported |
|---|---|
| `0.3.x` | Yes |
| `< 0.3.0` | No |

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately via **GitHub Security Advisories** on this repository:
`https://github.com/MarblemanPrime/vpn-switcher/security/advisories/new`

Include:
- A description of the issue and its potential impact
- Steps to reproduce or a minimal proof of concept
- Affected version and Linux distribution / ProtonVPN backend (`vpn-switcher detect`)

## Security Design

- `#![forbid(unsafe_code)]` and `#![deny(clippy::unwrap_used, clippy::expect_used)]` enforced in production code.
- Strict server-name and shortcut validation prior to subprocess or D-Bus execution.
- Bounded timeouts on all D-Bus calls and external commands; ANSI/control characters stripped from untrusted output.
- Private `0700`/`0600` state and lock files with symlink/FIFO rejection and atomic temp-file writes.
- Release downloads in `install.sh` enforce HTTPS (TLS 1.2+), anchored GitHub release URLs, strict SHA-256 verification, and tar path-traversal checks.
- Weekly automated dependency auditing via `rustsec/audit-check`.
