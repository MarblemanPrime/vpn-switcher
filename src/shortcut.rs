use serde::Serialize;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::dbus::shared_session_connection;
use crate::process::{command_exists_in_path, run_with_timeout};

pub const DEFAULT_SHORTCUT: &str = "Super+Ctrl+S";

const CMD_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SHORTCUT_LEN: usize = 64;

const GNOME_MEDIA_KEYS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const GNOME_CUSTOM_BASE: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/vpn-switcher/";
const GNOME_CUSTOM_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/vpn-switcher/";

const CINNAMON_MEDIA_KEYS_SCHEMA: &str = "org.cinnamon.desktop.keybindings";
const CINNAMON_CUSTOM_NAME: &str = "vpn-switcher";
const CINNAMON_CUSTOM_SCHEMA: &str = "org.cinnamon.desktop.keybindings.custom-keybinding:/org/cinnamon/desktop/keybindings/custom-keybindings/vpn-switcher/";

const XFCE_CHANNEL: &str = "xfce4-keyboard-shortcuts";
const KDE_TOGGLE_DESKTOP: &str = "vpn-switcher-toggle.desktop";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSpec {
    pub super_key: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

impl ShortcutSpec {
    pub fn default_binding() -> Self {
        Self {
            super_key: true,
            ctrl: true,
            alt: false,
            shift: false,
            key: "s".to_string(),
        }
    }

    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("Shortcut cannot be empty.".to_string());
        }
        if trimmed.len() > MAX_SHORTCUT_LEN {
            return Err(format!("Shortcut exceeds {MAX_SHORTCUT_LEN} characters."));
        }
        if !trimmed.is_ascii()
            || trimmed.bytes().any(|b| {
                b.is_ascii_control()
                    || matches!(b, b';' | b'|' | b'&' | b'$' | b'`' | b'"' | b'\'' | b'\\')
            })
        {
            return Err(format!("Invalid characters in shortcut: {trimmed}"));
        }

        let tokens = if trimmed.contains('<') && trimmed.contains('>') {
            parse_gtk_tokens(trimmed)?
        } else {
            trimmed
                .split('+')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        };

        if tokens.is_empty() {
            return Err(format!("Invalid shortcut: {trimmed}"));
        }

        let mut super_key = false;
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut key: Option<String> = None;

        for tok in tokens {
            let lower = tok.to_ascii_lowercase();
            match lower.as_str() {
                "super" | "meta" | "win" | "mod4" => super_key = true,
                "ctrl" | "control" | "primary" => ctrl = true,
                "alt" | "mod1" => alt = true,
                "shift" => shift = true,
                _ => {
                    if key.is_some() {
                        return Err(format!(
                            "Shortcut must contain exactly one non-modifier key: {trimmed}"
                        ));
                    }
                    key = Some(normalize_key(&tok)?);
                }
            }
        }

        if !(super_key || ctrl || alt || shift) {
            return Err(format!(
                "Shortcut must include at least one modifier (e.g. {DEFAULT_SHORTCUT}): {trimmed}"
            ));
        }

        let Some(final_key) = key else {
            return Err(format!("Shortcut is missing a key: {trimmed}"));
        };

        Ok(Self {
            super_key,
            ctrl,
            alt,
            shift,
            key: final_key,
        })
    }

    pub fn to_display(&self) -> String {
        let mut parts = Vec::new();
        if self.super_key {
            parts.push("Super".to_string());
        }
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        let key_disp = if self.key.len() == 1 {
            self.key.to_ascii_uppercase()
        } else {
            self.key.clone()
        };
        parts.push(key_disp);
        parts.join("+")
    }

    pub fn to_gtk_accel(&self) -> String {
        let mut out = String::new();
        if self.super_key {
            out.push_str("<Super>");
        }
        if self.ctrl {
            out.push_str("<Control>");
        }
        if self.alt {
            out.push_str("<Alt>");
        }
        if self.shift {
            out.push_str("<Shift>");
        }
        out.push_str(&self.key);
        out
    }

    pub fn to_xfce_accel(&self) -> String {
        let mut out = String::new();
        if self.super_key {
            out.push_str("<Super>");
        }
        if self.ctrl {
            out.push_str("<Primary>");
        }
        if self.alt {
            out.push_str("<Alt>");
        }
        if self.shift {
            out.push_str("<Shift>");
        }
        out.push_str(&self.key);
        out
    }

    pub fn to_kde_accel(&self) -> String {
        let mut parts = Vec::new();
        if self.super_key {
            parts.push("Meta".to_string());
        }
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        let key_disp = match self.key.as_str() {
            "Page_Up" => "PgUp".to_string(),
            "Page_Down" => "PgDown".to_string(),
            key if key.len() == 1 => key.to_ascii_uppercase(),
            _ => self.key.clone(),
        };
        parts.push(key_disp);
        parts.join("+")
    }

    pub fn to_sway_hint(&self, command: &str) -> String {
        let mut parts = Vec::new();
        if self.super_key {
            parts.push("$mod");
        }
        if self.ctrl {
            parts.push("Control");
        }
        if self.alt {
            parts.push("Mod1");
        }
        if self.shift {
            parts.push("Shift");
        }
        let key = self.key.to_ascii_lowercase();
        parts.push(&key);
        format!("bindsym {} exec {}", parts.join("+"), command)
    }

    pub fn to_hyprland_hint(&self, command: &str) -> String {
        let mut mods = Vec::new();
        if self.super_key {
            mods.push("SUPER");
        }
        if self.ctrl {
            mods.push("CTRL");
        }
        if self.alt {
            mods.push("ALT");
        }
        if self.shift {
            mods.push("SHIFT");
        }
        format!(
            "bind = {}, {}, exec, {}",
            mods.join(" "),
            self.key.to_ascii_uppercase(),
            command
        )
    }
}

fn parse_gtk_tokens(raw: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut rest = raw.trim();
    while let Some(after_open) = rest.strip_prefix('<') {
        let Some(end) = after_open.find('>') else {
            return Err(format!("Malformed modifier in shortcut: {raw}"));
        };
        let mod_name = after_open[..end].trim();
        if mod_name.is_empty() {
            return Err(format!("Empty modifier in shortcut: {raw}"));
        }
        tokens.push(mod_name.to_string());
        rest = after_open[end + 1..].trim();
    }
    if !rest.is_empty() {
        tokens.push(rest.to_string());
    }
    Ok(tokens)
}

fn normalize_key(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let [b] = trimmed.as_bytes() {
        if b.is_ascii_alphanumeric() {
            return Ok((b.to_ascii_lowercase() as char).to_string());
        }
        return Err(format!("Unsupported key in shortcut: {trimmed}"));
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some(num_str) = lower.strip_prefix('f')
        && let Ok(n) = num_str.parse::<u8>()
        && (1..=12).contains(&n)
    {
        return Ok(format!("F{n}"));
    }

    match lower.as_str() {
        "space" => Ok("space".to_string()),
        "tab" => Ok("Tab".to_string()),
        "insert" => Ok("Insert".to_string()),
        "home" => Ok("Home".to_string()),
        "end" => Ok("End".to_string()),
        "page_up" | "pageup" | "pgup" => Ok("Page_Up".to_string()),
        "page_down" | "pagedown" | "pgdown" => Ok("Page_Down".to_string()),
        "up" => Ok("Up".to_string()),
        "down" => Ok("Down".to_string()),
        "left" => Ok("Left".to_string()),
        "right" => Ok("Right".to_string()),
        _ => Err(format!("Unsupported key in shortcut: {trimmed}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutBackend {
    Gnome,
    Cinnamon,
    Xfce,
    Kde,
    Unsupported,
}

impl ShortcutBackend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gnome => "gnome",
            Self::Cinnamon => "cinnamon",
            Self::Xfce => "xfce",
            Self::Kde => "kde",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShortcutStatus {
    pub enabled: bool,
    pub binding: Option<String>,
    pub backend: ShortcutBackend,
    pub command: String,
}

pub fn detect_shortcut_backend_with<F, G>(
    desktop_raw: &str,
    has_cmd: F,
    has_gnome_schema: G,
) -> ShortcutBackend
where
    F: Fn(&str) -> bool,
    G: Fn() -> bool,
{
    let desktop = desktop_raw.trim().to_ascii_lowercase();

    if desktop.contains("cinnamon") && has_cmd("gsettings") {
        return ShortcutBackend::Cinnamon;
    }
    if (desktop.contains("gnome")
        || desktop.contains("ubuntu")
        || desktop.contains("unity")
        || desktop.contains("budgie")
        || desktop.contains("pop"))
        && has_cmd("gsettings")
    {
        return ShortcutBackend::Gnome;
    }
    if desktop.contains("xfce") && has_cmd("xfconf-query") {
        return ShortcutBackend::Xfce;
    }
    if desktop.contains("kde") && (has_cmd("kwriteconfig6") || has_cmd("kwriteconfig5")) {
        return ShortcutBackend::Kde;
    }
    if desktop.is_empty() && has_cmd("gsettings") && has_gnome_schema() {
        return ShortcutBackend::Gnome;
    }
    ShortcutBackend::Unsupported
}

pub fn detect_shortcut_backend() -> ShortcutBackend {
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    detect_shortcut_backend_with(&desktop, command_exists_in_path, gnome_media_keys_available)
}

fn gnome_media_keys_available() -> bool {
    let mut cmd = Command::new("gsettings");
    cmd.args(["get", GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings"]);
    run_with_timeout(&mut cmd, None, CMD_TIMEOUT).is_ok_and(|o| o.status.success())
}

pub fn escape_desktop_exec_arg(arg: &str) -> String {
    let sanitized: String = arg.chars().filter(|c| !c.is_control()).collect();
    let needs_quotes = sanitized.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '\\'
                    | '$'
                    | '`'
                    | ';'
                    | '|'
                    | '&'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '*'
                    | '?'
                    | '~'
                    | '='
                    | '#'
            )
    });
    if !needs_quotes {
        return sanitized;
    }
    let mut out = String::with_capacity(sanitized.len() + 4);
    out.push('"');
    for ch in sanitized.chars() {
        if matches!(ch, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

pub fn resolve_toggle_command() -> String {
    let bin_path = installed_binary_path()
        .filter(|p| p.exists())
        .or_else(|| env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("vpn-switcher"));
    let bin_str = escape_desktop_exec_arg(&bin_path.to_string_lossy());
    format!("{bin_str} toggle")
}

fn installed_binary_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".local").join("bin").join("vpn-switcher"))
}

pub fn shortcut_status() -> ShortcutStatus {
    let backend = detect_shortcut_backend();
    let command = resolve_toggle_command();
    match backend {
        ShortcutBackend::Gnome => gnome_status(command),
        ShortcutBackend::Cinnamon => cinnamon_status(command),
        ShortcutBackend::Xfce => xfce_status(command),
        ShortcutBackend::Kde => kde_status(command),
        ShortcutBackend::Unsupported => ShortcutStatus {
            enabled: false,
            binding: None,
            backend,
            command,
        },
    }
}

pub fn enable_shortcut(spec: &ShortcutSpec) -> Result<ShortcutStatus, String> {
    let backend = detect_shortcut_backend();
    let command = resolve_toggle_command();
    match backend {
        ShortcutBackend::Gnome => gnome_enable(spec, &command),
        ShortcutBackend::Cinnamon => cinnamon_enable(spec, &command),
        ShortcutBackend::Xfce => xfce_enable(spec, &command),
        ShortcutBackend::Kde => kde_enable(spec, &command),
        ShortcutBackend::Unsupported => {
            let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".to_string());
            Err(format!(
                "Automatic shortcut registration is not supported on desktop '{desktop}'. Add manually:\n  Sway/i3:  {}\n  Hyprland: {}",
                spec.to_sway_hint(&command),
                spec.to_hyprland_hint(&command)
            ))
        }
    }
}

pub fn disable_shortcut() -> Result<ShortcutStatus, String> {
    let backend = detect_shortcut_backend();
    let command = resolve_toggle_command();
    match backend {
        ShortcutBackend::Gnome => gnome_disable(&command),
        ShortcutBackend::Cinnamon => cinnamon_disable(&command),
        ShortcutBackend::Xfce => xfce_disable(&command),
        ShortcutBackend::Kde => kde_disable(&command),
        ShortcutBackend::Unsupported => Ok(ShortcutStatus {
            enabled: false,
            binding: None,
            backend,
            command,
        }),
    }
}

pub fn parse_gvariant_string_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "@as []" || trimmed == "[]" {
        return Vec::new();
    }
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);

    let mut items = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() || ch == ',' {
            chars.next();
            continue;
        }
        if ch == '\'' || ch == '"' {
            let quote = ch;
            chars.next();
            let mut val = String::new();
            let mut escaped = false;
            for c in chars.by_ref() {
                if escaped {
                    val.push(c);
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote {
                    break;
                } else {
                    val.push(c);
                }
            }
            let cleaned = val.trim();
            if !cleaned.is_empty() {
                items.push(cleaned.to_string());
            }
        } else {
            let mut val = String::new();
            while let Some(&c) = chars.peek() {
                if c == ',' {
                    break;
                }
                val.push(c);
                chars.next();
            }
            let cleaned = val.trim();
            if !cleaned.is_empty() {
                items.push(cleaned.to_string());
            }
        }
    }
    items
}

pub fn format_gvariant_string_list(items: &[String]) -> String {
    if items.is_empty() {
        return "@as []".to_string();
    }
    let quoted: Vec<String> = items
        .iter()
        .map(|s| {
            let escaped = s.replace('\\', "\\\\").replace('\'', "\\'");
            format!("'{escaped}'")
        })
        .collect();
    format!("[{}]", quoted.join(", "))
}

fn gsettings_get(schema: &str, key: &str) -> Result<String, String> {
    let mut cmd = Command::new("gsettings");
    cmd.args(["get", schema, key]);
    let out = run_with_timeout(&mut cmd, None, CMD_TIMEOUT)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn gsettings_set(schema: &str, key: &str, value: &str) -> Result<(), String> {
    let mut cmd = Command::new("gsettings");
    cmd.args(["set", schema, key, value]);
    let out = run_with_timeout(&mut cmd, None, CMD_TIMEOUT)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

fn gnome_status(command: String) -> ShortcutStatus {
    let list_raw = gsettings_get(GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings").unwrap_or_default();
    let entries = parse_gvariant_string_list(&list_raw);
    if !entries.iter().any(|e| e == GNOME_CUSTOM_BASE) {
        return ShortcutStatus {
            enabled: false,
            binding: None,
            backend: ShortcutBackend::Gnome,
            command,
        };
    }

    let raw_binding = gsettings_get(GNOME_CUSTOM_SCHEMA, "binding").unwrap_or_default();
    let cleaned = raw_binding.trim().trim_matches('\'').trim();
    let parsed_disp = ShortcutSpec::parse(cleaned)
        .map(|s| s.to_display())
        .ok()
        .or_else(|| {
            if cleaned.is_empty() {
                None
            } else {
                Some(cleaned.to_string())
            }
        });
    let enabled = parsed_disp.is_some();
    ShortcutStatus {
        enabled,
        binding: parsed_disp,
        backend: ShortcutBackend::Gnome,
        command,
    }
}

fn gnome_enable(spec: &ShortcutSpec, command: &str) -> Result<ShortcutStatus, String> {
    let list_raw = gsettings_get(GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings")?;
    let mut entries = parse_gvariant_string_list(&list_raw);

    gsettings_set(GNOME_CUSTOM_SCHEMA, "name", "VPN Switcher Toggle")?;
    gsettings_set(GNOME_CUSTOM_SCHEMA, "command", command)?;
    gsettings_set(GNOME_CUSTOM_SCHEMA, "binding", &spec.to_gtk_accel())?;

    if !entries.iter().any(|e| e == GNOME_CUSTOM_BASE) {
        entries.push(GNOME_CUSTOM_BASE.to_string());
        gsettings_set(
            GNOME_MEDIA_KEYS_SCHEMA,
            "custom-keybindings",
            &format_gvariant_string_list(&entries),
        )?;
    }

    Ok(ShortcutStatus {
        enabled: true,
        binding: Some(spec.to_display()),
        backend: ShortcutBackend::Gnome,
        command: command.to_string(),
    })
}

fn gnome_disable(command: &str) -> Result<ShortcutStatus, String> {
    let list_raw = gsettings_get(GNOME_MEDIA_KEYS_SCHEMA, "custom-keybindings")?;
    let mut entries = parse_gvariant_string_list(&list_raw);
    let before = entries.len();
    entries.retain(|e| e != GNOME_CUSTOM_BASE);
    if entries.len() != before {
        gsettings_set(
            GNOME_MEDIA_KEYS_SCHEMA,
            "custom-keybindings",
            &format_gvariant_string_list(&entries),
        )?;
    }
    let mut reset = Command::new("gsettings");
    reset.args(["reset-recursively", GNOME_CUSTOM_SCHEMA]);
    let _ = run_with_timeout(&mut reset, None, CMD_TIMEOUT);

    Ok(ShortcutStatus {
        enabled: false,
        binding: None,
        backend: ShortcutBackend::Gnome,
        command: command.to_string(),
    })
}

fn cinnamon_status(command: String) -> ShortcutStatus {
    let list_raw = gsettings_get(CINNAMON_MEDIA_KEYS_SCHEMA, "custom-list").unwrap_or_default();
    let entries = parse_gvariant_string_list(&list_raw);
    if !entries.iter().any(|e| e == CINNAMON_CUSTOM_NAME) {
        return ShortcutStatus {
            enabled: false,
            binding: None,
            backend: ShortcutBackend::Cinnamon,
            command,
        };
    }
    let raw_binding = gsettings_get(CINNAMON_CUSTOM_SCHEMA, "binding").unwrap_or_default();
    let inner = raw_binding
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('\'');
    let disp = ShortcutSpec::parse(inner).map(|s| s.to_display()).ok();
    ShortcutStatus {
        enabled: disp.is_some(),
        binding: disp,
        backend: ShortcutBackend::Cinnamon,
        command,
    }
}

fn cinnamon_enable(spec: &ShortcutSpec, command: &str) -> Result<ShortcutStatus, String> {
    let list_raw = gsettings_get(CINNAMON_MEDIA_KEYS_SCHEMA, "custom-list")?;
    let mut entries = parse_gvariant_string_list(&list_raw);

    gsettings_set(CINNAMON_CUSTOM_SCHEMA, "name", "VPN Switcher Toggle")?;
    gsettings_set(CINNAMON_CUSTOM_SCHEMA, "command", command)?;
    gsettings_set(
        CINNAMON_CUSTOM_SCHEMA,
        "binding",
        &format!("['{}']", spec.to_gtk_accel()),
    )?;

    if !entries.iter().any(|e| e == CINNAMON_CUSTOM_NAME) {
        entries.push(CINNAMON_CUSTOM_NAME.to_string());
        gsettings_set(
            CINNAMON_MEDIA_KEYS_SCHEMA,
            "custom-list",
            &format_gvariant_string_list(&entries),
        )?;
    }

    Ok(ShortcutStatus {
        enabled: true,
        binding: Some(spec.to_display()),
        backend: ShortcutBackend::Cinnamon,
        command: command.to_string(),
    })
}

fn cinnamon_disable(command: &str) -> Result<ShortcutStatus, String> {
    let list_raw = gsettings_get(CINNAMON_MEDIA_KEYS_SCHEMA, "custom-list")?;
    let mut entries = parse_gvariant_string_list(&list_raw);
    let before = entries.len();
    entries.retain(|e| e != CINNAMON_CUSTOM_NAME);
    if entries.len() != before {
        gsettings_set(
            CINNAMON_MEDIA_KEYS_SCHEMA,
            "custom-list",
            &format_gvariant_string_list(&entries),
        )?;
    }
    let mut reset = Command::new("gsettings");
    reset.args(["reset-recursively", CINNAMON_CUSTOM_SCHEMA]);
    let _ = run_with_timeout(&mut reset, None, CMD_TIMEOUT);

    Ok(ShortcutStatus {
        enabled: false,
        binding: None,
        backend: ShortcutBackend::Cinnamon,
        command: command.to_string(),
    })
}

fn xfce_find_binding(command: &str) -> Option<(String, String)> {
    let mut cmd = Command::new("xfconf-query");
    cmd.args(["-c", XFCE_CHANNEL, "-p", "/commands/custom", "-l", "-v"]);
    let out = run_with_timeout(&mut cmd, None, CMD_TIMEOUT).ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let prop = parts.next()?;
        let val = parts.collect::<Vec<_>>().join(" ");
        if val == command || val.contains("vpn-switcher toggle") {
            let accel = prop.strip_prefix("/commands/custom/")?;
            let disp = ShortcutSpec::parse(accel)
                .map(|s| s.to_display())
                .unwrap_or_else(|_| accel.to_string());
            return Some((prop.to_string(), disp));
        }
    }
    None
}

fn xfce_status(command: String) -> ShortcutStatus {
    if let Some((_, disp)) = xfce_find_binding(&command) {
        ShortcutStatus {
            enabled: true,
            binding: Some(disp),
            backend: ShortcutBackend::Xfce,
            command,
        }
    } else {
        ShortcutStatus {
            enabled: false,
            binding: None,
            backend: ShortcutBackend::Xfce,
            command,
        }
    }
}

fn xfce_enable(spec: &ShortcutSpec, command: &str) -> Result<ShortcutStatus, String> {
    let _ = xfce_disable(command);
    let prop = format!("/commands/custom/{}", spec.to_xfce_accel());
    let mut cmd = Command::new("xfconf-query");
    cmd.args([
        "-c",
        XFCE_CHANNEL,
        "-p",
        &prop,
        "-n",
        "-t",
        "string",
        "-s",
        command,
    ]);
    let out = run_with_timeout(&mut cmd, None, CMD_TIMEOUT)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(ShortcutStatus {
        enabled: true,
        binding: Some(spec.to_display()),
        backend: ShortcutBackend::Xfce,
        command: command.to_string(),
    })
}

fn xfce_disable(command: &str) -> Result<ShortcutStatus, String> {
    if let Some((prop, _)) = xfce_find_binding(command) {
        let mut cmd = Command::new("xfconf-query");
        cmd.args(["-c", XFCE_CHANNEL, "-p", &prop, "-r"]);
        let _ = run_with_timeout(&mut cmd, None, CMD_TIMEOUT);
    }
    Ok(ShortcutStatus {
        enabled: false,
        binding: None,
        backend: ShortcutBackend::Xfce,
        command: command.to_string(),
    })
}

fn kwriteconfig_bin() -> Option<&'static str> {
    if command_exists_in_path("kwriteconfig6") {
        Some("kwriteconfig6")
    } else if command_exists_in_path("kwriteconfig5") {
        Some("kwriteconfig5")
    } else {
        None
    }
}

fn kde_desktop_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("applications").join(KDE_TOGGLE_DESKTOP))
}

fn kde_status(command: String) -> ShortcutStatus {
    let desktop_exists = kde_desktop_path().is_some_and(|p| p.exists());
    let kread = if command_exists_in_path("kreadconfig6") {
        Some("kreadconfig6")
    } else if command_exists_in_path("kreadconfig5") {
        Some("kreadconfig5")
    } else {
        None
    };

    if desktop_exists && let Some(bin) = kread {
        let mut cmd = Command::new(bin);
        cmd.args([
            "--file",
            "kglobalshortcutsrc",
            "--group",
            "services",
            "--group",
            KDE_TOGGLE_DESKTOP,
            "--key",
            "_launch",
        ]);
        if let Ok(out) = run_with_timeout(&mut cmd, None, CMD_TIMEOUT)
            && out.status.success()
        {
            let raw = String::from_utf8_lossy(&out.stdout);
            let first = raw.trim().split(',').next().unwrap_or("").trim();
            if !first.is_empty() && first != "none" {
                let disp = ShortcutSpec::parse(first)
                    .map(|s| s.to_display())
                    .unwrap_or_else(|_| first.to_string());
                return ShortcutStatus {
                    enabled: true,
                    binding: Some(disp),
                    backend: ShortcutBackend::Kde,
                    command,
                };
            }
        }
    }

    ShortcutStatus {
        enabled: false,
        binding: None,
        backend: ShortcutBackend::Kde,
        command,
    }
}

fn kde_enable(spec: &ShortcutSpec, command: &str) -> Result<ShortcutStatus, String> {
    let Some(kwrite) = kwriteconfig_bin() else {
        return Err("kwriteconfig6/kwriteconfig5 not found.".to_string());
    };
    let Some(desktop_path) = kde_desktop_path() else {
        return Err("Unable to resolve XDG data directory for KDE desktop entry.".to_string());
    };
    let Some(parent) = desktop_path.parent() else {
        return Err("Unable to resolve XDG applications directory.".to_string());
    };
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let safe_cmd: String = command.chars().filter(|c| !c.is_control()).collect();
    let kde_accel = spec.to_kde_accel();
    let desktop_content = format!(
        "[Desktop Entry]\nType=Application\nName=VPN Switcher Toggle\nExec={safe_cmd}\nIcon=vpn-switcher\nNoDisplay=true\nX-KDE-Shortcuts={kde_accel}\n"
    );
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(
        ".vpn-switcher-toggle.{}.{}.tmp",
        std::process::id(),
        nanos
    ));
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp_path)
            .map_err(|e| e.to_string())?;
        file.write_all(desktop_content.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    if let Err(err) = fs::rename(&tmp_path, &desktop_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    kde_rebuild_sycoca();

    let val = format!("{kde_accel},none,VPN Switcher Toggle");
    let mut cmd = Command::new(kwrite);
    cmd.args([
        "--file",
        "kglobalshortcutsrc",
        "--group",
        "services",
        "--group",
        KDE_TOGGLE_DESKTOP,
        "--key",
        "_launch",
        &val,
    ]);
    let out = run_with_timeout(&mut cmd, None, CMD_TIMEOUT)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    kde_reload();

    Ok(ShortcutStatus {
        enabled: true,
        binding: Some(spec.to_display()),
        backend: ShortcutBackend::Kde,
        command: command.to_string(),
    })
}

fn kde_disable(command: &str) -> Result<ShortcutStatus, String> {
    if let Some(conn) = shared_session_connection() {
        let _ = zbus::block_on(conn.call_method(
            Some("org.kde.kglobalaccel"),
            "/kglobalaccel",
            Some("org.kde.KGlobalAccel"),
            "unregister",
            &(KDE_TOGGLE_DESKTOP, "_launch"),
        ));
    }
    if let Some(kwrite) = kwriteconfig_bin() {
        let mut cmd = Command::new(kwrite);
        cmd.args([
            "--file",
            "kglobalshortcutsrc",
            "--group",
            "services",
            "--group",
            KDE_TOGGLE_DESKTOP,
            "--key",
            "_launch",
            "--delete",
        ]);
        let _ = run_with_timeout(&mut cmd, None, CMD_TIMEOUT);
    }
    if let Some(desktop_path) = kde_desktop_path()
        && Path::new(&desktop_path).exists()
    {
        let _ = fs::remove_file(desktop_path);
    }
    kde_rebuild_sycoca();
    kde_reload();

    Ok(ShortcutStatus {
        enabled: false,
        binding: None,
        backend: ShortcutBackend::Kde,
        command: command.to_string(),
    })
}

fn kde_rebuild_sycoca() {
    for bin in ["kbuildsycoca6", "kbuildsycoca5"] {
        if command_exists_in_path(bin) {
            let mut cmd = Command::new(bin);
            let _ = run_with_timeout(&mut cmd, None, CMD_TIMEOUT);
            break;
        }
    }
}

fn kde_reload() {
    if command_exists_in_path("kwriteconfig6") {
        if command_exists_in_path("systemctl") {
            let mut is_active = Command::new("systemctl");
            is_active.args([
                "--user",
                "is-active",
                "--quiet",
                "plasma-kglobalaccel.service",
            ]);
            if run_with_timeout(&mut is_active, None, CMD_TIMEOUT).is_ok_and(|o| o.status.success())
            {
                let mut restart = Command::new("systemctl");
                restart.args(["--user", "try-restart", "plasma-kglobalaccel.service"]);
                let _ = run_with_timeout(&mut restart, None, CMD_TIMEOUT);
            }
        }
    } else if command_exists_in_path("kquitapp5") {
        let mut cmd = Command::new("kquitapp5");
        cmd.arg("kglobalaccel5");
        if !run_with_timeout(&mut cmd, None, CMD_TIMEOUT).is_ok_and(|o| o.status.success()) {
            let mut fallback = Command::new("kquitapp5");
            fallback.arg("kglobalaccel");
            let _ = run_with_timeout(&mut fallback, None, CMD_TIMEOUT);
        }
    }
    if let Some(conn) = shared_session_connection() {
        let _ = zbus::block_on(conn.call_method(
            Some("org.kde.KWin"),
            "/KWin",
            Some("org.kde.KWin"),
            "reconfigure",
            &(),
        ));
    }
}
