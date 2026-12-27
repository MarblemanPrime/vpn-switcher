use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ksni::Tray;
use vpn_switcher::icons::{IconState, render_icon};
use vpn_switcher::manager::{ActiveVpn, VpnManager, VpnStatus};
use vpn_switcher::nm::parse_nm_active_connection_id;
use vpn_switcher::process::{command_exists_in_path, run_with_timeout, sanitize_output_snippet};
use vpn_switcher::proton::{
    JSON_SENTINEL, ProtonBackend, ProtonConnectOutcome, ProtonInstallKind,
    parse_nmcli_proton_server, parse_sentinel_json, split_nmcli_terse_line,
};
use vpn_switcher::shortcut::{
    DEFAULT_SHORTCUT, ShortcutBackend, ShortcutSpec, detect_shortcut_backend_with,
    escape_desktop_exec_arg, format_gvariant_string_list, parse_gvariant_string_list,
};
use vpn_switcher::state::{
    MAX_RECENT_SERVERS, StateStore, SwitcherState, is_valid_server_name,
    read_proton_persisted_server_from_paths, read_proton_recents_server_from_paths,
    resolve_lock_path,
};
use vpn_switcher::tray::{VpnTray, icon_state_for, resolve_visuals};
use vpn_switcher::warp::{
    WarpBackend, WarpState, parse_warp_status_output, should_fallback_from_json_flag,
};

fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "vpn-switcher-test-{}-{}-{}",
        name,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Clone)]
struct FakeWarp {
    status: Arc<Mutex<WarpState>>,
    status_calls: Arc<AtomicUsize>,
    connect_calls: Arc<AtomicUsize>,
    disconnect_calls: Arc<AtomicUsize>,
}

impl FakeWarp {
    fn new(initial: WarpState) -> Self {
        Self {
            status: Arc::new(Mutex::new(initial)),
            status_calls: Arc::new(AtomicUsize::new(0)),
            connect_calls: Arc::new(AtomicUsize::new(0)),
            disconnect_calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl WarpBackend for FakeWarp {
    fn get_status(&self) -> WarpState {
        self.status_calls.fetch_add(1, Ordering::SeqCst);
        *self.status.lock().unwrap()
    }

    fn connect(&self, _timeout: Duration) -> Result<String, String> {
        self.connect_calls.fetch_add(1, Ordering::SeqCst);
        *self.status.lock().unwrap() = WarpState::Connected;
        Ok("Connected to Cloudflare WARP.".to_string())
    }

    fn disconnect(&self, _timeout: Duration) -> Result<String, String> {
        self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
        *self.status.lock().unwrap() = WarpState::Disconnected;
        Ok("Disconnected Cloudflare WARP.".to_string())
    }
}

#[derive(Clone)]
struct FakeProton {
    active: Arc<Mutex<Option<String>>>,
    fallback: Option<String>,
    connect_calls: Arc<Mutex<Vec<Option<String>>>>,
    disconnect_calls: Arc<AtomicUsize>,
    connect_delay: Duration,
}

impl FakeProton {
    fn new(active: Option<&str>, fallback: Option<&str>) -> Self {
        Self {
            active: Arc::new(Mutex::new(active.map(ToString::to_string))),
            fallback: fallback.map(ToString::to_string),
            connect_calls: Arc::new(Mutex::new(Vec::new())),
            disconnect_calls: Arc::new(AtomicUsize::new(0)),
            connect_delay: Duration::ZERO,
        }
    }
}

impl ProtonBackend for FakeProton {
    fn detect_install_kind(&self) -> ProtonInstallKind {
        ProtonInstallKind::NativePythonApi
    }

    fn get_active_server(&self) -> Option<String> {
        self.active.lock().unwrap().clone()
    }

    fn resolve_fallback_server(&self) -> Option<String> {
        self.fallback.clone()
    }

    fn disconnect(&self, _timeout: Duration) -> Result<String, String> {
        self.disconnect_calls.fetch_add(1, Ordering::SeqCst);
        *self.active.lock().unwrap() = None;
        Ok("Disconnected ProtonVPN.".to_string())
    }

    fn connect(
        &self,
        server_name: Option<&str>,
        _timeout: Duration,
    ) -> Result<ProtonConnectOutcome, String> {
        self.connect_calls
            .lock()
            .unwrap()
            .push(server_name.map(ToString::to_string));
        if !self.connect_delay.is_zero() {
            thread::sleep(self.connect_delay);
        }
        let chosen = server_name.unwrap_or("NL#1").to_string();
        *self.active.lock().unwrap() = Some(chosen.clone());
        Ok(ProtonConnectOutcome {
            server: Some(chosen.clone()),
            message: format!("Connected to ProtonVPN ({chosen})."),
            fallback: false,
        })
    }
}

#[test]
fn state_store_missing_and_corrupt_return_defaults() {
    let dir = temp_dir("state-defaults");
    let store = StateStore::new(dir.join("missing.json"));
    assert_eq!(store.load(), SwitcherState::default());

    let corrupt_path = dir.join("corrupt.json");
    fs::write(&corrupt_path, "{not valid json").unwrap();
    let corrupt_store = StateStore::new(corrupt_path);
    assert_eq!(corrupt_store.load(), SwitcherState::default());

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn state_store_roundtrip_and_recent_dedup_cap() {
    let dir = temp_dir("state-roundtrip");
    let store = StateStore::new(dir.join("nested").join("state.json"));

    let saved = SwitcherState {
        last_proton_server: Some("FR#185".to_string()),
        recent_proton_servers: vec!["FR#185".to_string(), "CH#12".to_string()],
        last_active_vpn: Some("proton".to_string()),
        shortcut_binding: None,
    };
    store.save(&saved).unwrap();
    assert_eq!(store.load(), saved);

    for idx in 1..=8 {
        store
            .record_proton_server(&format!("FR#{idx}"), Some("proton"))
            .unwrap();
    }
    let state = store.record_proton_server("FR#4", Some("proton")).unwrap();
    assert_eq!(state.last_proton_server.as_deref(), Some("FR#4"));
    assert_eq!(state.recent_proton_servers.len(), MAX_RECENT_SERVERS);
    assert_eq!(
        state.recent_proton_servers.first().map(String::as_str),
        Some("FR#4")
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn proton_persistence_and_recents_readers_work_across_paths() {
    let dir = temp_dir("proton-files");
    let missing = dir.join("missing.json");
    let persist = dir.join("connection_persistence.json");
    fs::write(
        &persist,
        r#"{"connection_id":"abc","server":{"server_name":"FR#185"}}"#,
    )
    .unwrap();
    assert_eq!(
        read_proton_persisted_server_from_paths(&[missing.clone(), persist.clone()]).as_deref(),
        Some("FR#185")
    );

    let recents = dir.join("recents.json");
    fs::write(&recents, r#"[{"server_name":"DE#42"},{"country":"nl"}]"#).unwrap();
    assert_eq!(
        read_proton_recents_server_from_paths(&[missing.clone(), recents.clone()]).as_deref(),
        Some("DE#42")
    );

    fs::write(&recents, r#"{"items":[{"country":"ch"}]}"#).unwrap();
    assert_eq!(
        read_proton_recents_server_from_paths(&[recents]).as_deref(),
        Some("CH")
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn warp_status_parsers_handle_json_and_text() {
    assert_eq!(
        parse_warp_status_output(r#"{"status":"Connected"}"#),
        WarpState::Connected
    );
    assert_eq!(
        parse_warp_status_output(r#"{"status":"Connecting"}"#),
        WarpState::Connecting
    );
    assert_eq!(
        parse_warp_status_output(r#"{"status":"Disconnected"}"#),
        WarpState::Disconnected
    );
    assert_eq!(
        parse_warp_status_output("Status update: Connected"),
        WarpState::Connected
    );
    assert_eq!(
        parse_warp_status_output("Status update: Disconnected"),
        WarpState::Disconnected
    );
    assert_eq!(parse_warp_status_output(""), WarpState::Error);
}

#[test]
fn nmcli_parser_handles_escaped_colons_proton0_and_excludes_killswitch() {
    let fields = split_nmcli_terse_line(r"My\:WiFi:802-11-wireless:wlan0:activated");
    assert_eq!(
        fields,
        vec!["My:WiFi", "802-11-wireless", "wlan0", "activated"]
    );

    let active = "\
HomeWiFi:802-11-wireless:wlp0s20f3:activated
pvpn-killswitch-ipv6:dummy:pvpnks0:activated
ProtonVPN FR#185:wireguard:proton0:activated
";
    assert_eq!(
        parse_nmcli_proton_server(active, None).as_deref(),
        Some("FR#185")
    );

    let proton0_only = "CustomWG:wireguard:proton0:activated\n";
    assert_eq!(
        parse_nmcli_proton_server(proton0_only, Some("CH#9")).as_deref(),
        Some("CH#9")
    );

    let killswitch_only = "pvpn-killswitch-ipv6:dummy:pvpnks0:activated\n";
    assert_eq!(
        parse_nmcli_proton_server(killswitch_only, Some("FR#185")),
        None
    );
}

#[test]
fn sentinel_json_parser_ignores_noisy_stdout() {
    let noisy = format!(
        "Split tunneling backend not found\nDebug log\n{JSON_SENTINEL}{{\"ok\":true,\"server\":\"FR#185\"}}\n"
    );
    assert_eq!(
        parse_sentinel_json(&noisy).as_deref(),
        Some(r#"{"ok":true,"server":"FR#185"}"#)
    );
    assert_eq!(parse_sentinel_json("plain text"), None);
}

#[test]
fn manager_switch_and_toggle_orchestration() {
    let dir = temp_dir("manager");
    let store = StateStore::new(dir.join("state.json"));
    let warp = FakeWarp::new(WarpState::Disconnected);
    let proton = FakeProton::new(Some("FR#185"), None);
    let mgr = VpnManager::new(
        store.clone(),
        Box::new(warp.clone()),
        Box::new(proton.clone()),
    );

    let to_warp = mgr.switch_to_warp();
    assert!(to_warp.ok);
    assert_eq!(to_warp.target, "warp");
    assert_eq!(proton.disconnect_calls.load(Ordering::SeqCst), 1);
    assert_eq!(warp.connect_calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.load().last_proton_server.as_deref(), Some("FR#185"));
    assert_eq!(store.load().last_active_vpn.as_deref(), Some("warp"));

    let before_toggle_calls = warp.status_calls.load(Ordering::SeqCst);
    let back_to_proton = mgr.toggle();
    assert_eq!(
        warp.status_calls.load(Ordering::SeqCst) - before_toggle_calls,
        2
    );
    assert!(back_to_proton.ok);
    assert_eq!(back_to_proton.target, "proton");
    assert_eq!(back_to_proton.server.as_deref(), Some("FR#185"));
    assert_eq!(warp.disconnect_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *proton.connect_calls.lock().unwrap(),
        vec![Some("FR#185".to_string())]
    );

    let disc = mgr.disconnect_all();
    assert!(disc.ok);
    assert_eq!(disc.target, "disconnect");
    assert_eq!(store.load().last_active_vpn, None);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn manager_falls_back_to_fastest_and_enforces_switch_lock() {
    let dir = temp_dir("manager-lock");
    let store = StateStore::new(dir.join("state.json"));
    let warp = FakeWarp::new(WarpState::Connected);
    let mut proton = FakeProton::new(None, None);
    proton.connect_delay = Duration::from_millis(180);

    let mgr = Arc::new(VpnManager::new(
        store.clone(),
        Box::new(warp),
        Box::new(proton.clone()),
    ));

    let mgr_bg = Arc::clone(&mgr);
    let handle = thread::spawn(move || mgr_bg.switch_to_proton(None));
    thread::sleep(Duration::from_millis(40));
    let busy = mgr.switch_to_warp();
    let first = handle.join().unwrap();

    assert!(!busy.ok);
    assert_eq!(busy.target, "busy");
    assert!(first.ok);
    assert_eq!(first.server.as_deref(), Some("NL#1"));
    assert_eq!(*proton.connect_calls.lock().unwrap(), vec![None]);
    assert_eq!(store.load().last_proton_server.as_deref(), Some("NL#1"));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn icons_and_tray_menu_invariants() {
    for state in [
        IconState::Warp,
        IconState::Proton,
        IconState::Off,
        IconState::Switching,
        IconState::Both,
    ] {
        let icon = render_icon(state);
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
        assert_eq!(icon.data.len(), 32 * 32 * 4);
        assert!(icon.data.iter().any(|&b| b != 0));
    }

    let (tx, _rx) = std::sync::mpsc::sync_channel(8);
    let status = VpnStatus {
        warp_state: WarpState::Connected,
        proton_state: "disconnected",
        proton_server: None,
        last_proton_server: Some("FR#185".to_string()),
        recent_proton_servers: vec!["FR#185".to_string(), "CH#12".to_string()],
        switching: false,
        switching_message: String::new(),
        active_vpn: ActiveVpn::Warp,
    };
    let (icon_state, title, desc) = resolve_visuals(&status);
    assert_eq!(icon_state, IconState::Warp);
    assert_eq!(icon_state_for(&status), IconState::Warp);
    assert!(title.contains("WARP"));
    assert!(desc.contains("FR#185"));

    let tray = VpnTray::new(status, tx);
    assert_eq!(tray.id(), "vpn-switcher");
    let menu = tray.menu();
    assert!(menu.len() >= 8);
}

#[test]
fn server_name_validation_and_state_sanitization() {
    assert!(is_valid_server_name("FR#197"));
    assert!(is_valid_server_name("US-FREE#12"));
    assert!(is_valid_server_name("CH"));
    assert!(is_valid_server_name("nl_01.proton"));

    assert!(!is_valid_server_name(""));
    assert!(!is_valid_server_name("   "));
    assert!(!is_valid_server_name("-f"));
    assert!(!is_valid_server_name("--protocol=udp"));
    assert!(!is_valid_server_name("FR#1;rm -rf"));
    assert!(!is_valid_server_name("FR 197"));
    assert!(!is_valid_server_name(&"A".repeat(65)));

    let dirty = SwitcherState {
        last_proton_server: Some("-bad".to_string()),
        recent_proton_servers: vec![
            "--flag".to_string(),
            "FR#197".to_string(),
            "bad;cmd".to_string(),
        ],
        last_active_vpn: Some("unknown".to_string()),
        shortcut_binding: Some("super+ctrl+s".to_string()),
    };
    let clean = dirty.normalized();
    assert_eq!(clean.last_proton_server, None);
    assert_eq!(clean.recent_proton_servers, vec!["FR#197".to_string()]);
    assert_eq!(clean.last_active_vpn, None);
    assert_eq!(clean.shortcut_binding.as_deref(), Some("Super+Ctrl+S"));
}

#[test]
fn manager_rejects_invalid_server_name() {
    let dir = temp_dir("manager-invalid-srv");
    let store = StateStore::new(dir.join("state.json"));
    let warp = FakeWarp::new(WarpState::Disconnected);
    let proton = FakeProton::new(None, None);
    let mgr = VpnManager::new(store, Box::new(warp), Box::new(proton));

    let res = mgr.switch_to_proton(Some("-f"));
    assert!(!res.ok);
    assert_eq!(res.target, "proton");
    assert!(res.message.contains("Invalid ProtonVPN server name"));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn process_runner_forwards_stdin_and_enforces_timeout() {
    let mut cat_cmd = Command::new("cat");
    let out = run_with_timeout(&mut cat_cmd, Some(b"hello-stdin"), Duration::from_secs(2)).unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello-stdin");

    let mut sleep_cmd = Command::new("sleep");
    sleep_cmd.arg("5");
    let err = run_with_timeout(&mut sleep_cmd, None, Duration::from_millis(120)).unwrap_err();
    assert!(err.contains("timed out"));
}

#[test]
fn path_lookup_and_private_lock_fallback() {
    assert!(command_exists_in_path("sh"));
    assert!(!command_exists_in_path(
        "definitely_nonexistent_vpn_binary_xyz"
    ));

    let fallback = resolve_lock_path(None);
    assert!(!fallback.starts_with("/tmp"));
    assert!(fallback.ends_with("tray.lock"));
}

#[test]
fn shortcut_spec_parsing_and_formatting() {
    let default_spec = ShortcutSpec::parse(DEFAULT_SHORTCUT).unwrap();
    assert_eq!(default_spec.to_display(), "Super+Ctrl+S");
    assert_eq!(default_spec.to_gtk_accel(), "<Super><Control>s");
    assert_eq!(default_spec.to_xfce_accel(), "<Super><Primary>s");
    assert_eq!(default_spec.to_kde_accel(), "Meta+Ctrl+S");

    let lower = ShortcutSpec::parse("super+ctrl+s").unwrap();
    assert_eq!(lower, default_spec);

    let gtk = ShortcutSpec::parse("<Primary><Super>s").unwrap();
    assert_eq!(gtk, default_spec);

    let fn_key = ShortcutSpec::parse("ctrl+alt+f12").unwrap();
    assert_eq!(fn_key.to_display(), "Ctrl+Alt+F12");
    assert_eq!(fn_key.to_gtk_accel(), "<Control><Alt>F12");

    assert!(ShortcutSpec::parse("s").is_err());
    assert!(ShortcutSpec::parse("").is_err());
    assert!(ShortcutSpec::parse("Super+Bogus+S").is_err());
    assert!(ShortcutSpec::parse("super+ctrl+s;rm").is_err());
}

#[test]
fn kde_page_shortcuts_roundtrip() {
    for (key, qt_key) in [("Page_Up", "PgUp"), ("Page_Down", "PgDown")] {
        let spec = ShortcutSpec::parse(&format!("Super+Ctrl+{key}")).unwrap();
        let accel = spec.to_kde_accel();
        assert_eq!(accel, format!("Meta+Ctrl+{qt_key}"));
        assert_eq!(ShortcutSpec::parse(&accel).unwrap(), spec);
        assert_eq!(spec.to_gtk_accel(), format!("<Super><Control>{key}"));
        assert_eq!(spec.to_xfce_accel(), format!("<Super><Primary>{key}"));
    }
}

#[test]
fn gvariant_string_list_roundtrip_and_preservation() {
    assert!(parse_gvariant_string_list("@as []").is_empty());
    assert_eq!(format_gvariant_string_list(&[]), "@as []");

    let existing = "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/']";
    let mut list = parse_gvariant_string_list(existing);
    assert_eq!(list.len(), 1);

    let vpn_path = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/vpn-switcher/";
    list.push(vpn_path.to_string());
    let encoded = format_gvariant_string_list(&list);
    let decoded = parse_gvariant_string_list(&encoded);
    assert_eq!(decoded.len(), 2);
    assert_eq!(
        decoded[0],
        "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/"
    );
    assert_eq!(decoded[1], vpn_path);

    list.retain(|p| p != vpn_path);
    assert_eq!(format_gvariant_string_list(&list), existing);
}

#[test]
fn nm_dbus_connection_id_parser_handles_proton_and_ignores_killswitch() {
    assert_eq!(
        parse_nm_active_connection_id("ProtonVPN FR#197").as_deref(),
        Some("FR#197")
    );
    assert_eq!(
        parse_nm_active_connection_id("ProtonVPN ").as_deref(),
        Some("ProtonVPN")
    );
    assert_eq!(parse_nm_active_connection_id("pvpn-killswitch"), None);
    assert_eq!(parse_nm_active_connection_id("HomeWiFi"), None);
}

#[test]
fn state_store_rejects_symlinks_and_serializes_concurrent_updates() {
    let dir = temp_dir("state-symlink-concurrent");
    let real_file = dir.join("real.json");
    fs::write(&real_file, r#"{"last_proton_server":"US#1"}"#).unwrap();
    let link_path = dir.join("link.json");
    symlink(&real_file, &link_path).unwrap();

    let symlink_store = StateStore::new(link_path);
    assert_eq!(symlink_store.load(), SwitcherState::default());

    let shared_store = StateStore::new(dir.join("shared.json"));
    let s1 = shared_store.clone();
    let s2 = shared_store.clone();
    let t1 = thread::spawn(move || {
        for i in 0..10 {
            s1.record_proton_server(&format!("FR#{i}"), Some("proton"))
                .unwrap();
        }
    });
    let t2 = thread::spawn(move || {
        for _ in 0..10 {
            s2.set_shortcut_binding(Some("Super+Ctrl+S")).unwrap();
        }
    });
    t1.join().unwrap();
    t2.join().unwrap();

    let final_state = shared_store.load();
    assert!(final_state.last_proton_server.is_some());
    assert_eq!(
        final_state.shortcut_binding.as_deref(),
        Some("Super+Ctrl+S")
    );
    assert_eq!(final_state.last_active_vpn.as_deref(), Some("proton"));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn process_runner_handles_grandchild_timeout_and_sanitizes_output() {
    let start = Instant::now();
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "(sleep 3 &) ; sleep 3"]);
    let err = run_with_timeout(&mut cmd, None, Duration::from_millis(150)).unwrap_err();
    assert!(err.contains("timed out"));
    assert!(start.elapsed() < Duration::from_millis(1200));

    let dirty = "\x1b[31mError:\x1b[0m\tbad\n\routput\x07 here   ";
    assert_eq!(sanitize_output_snippet(dirty, 50), "Error: bad output here");
    assert_eq!(sanitize_output_snippet("abcdefghij", 5), "abcde...");
}

#[test]
fn shortcut_hardening_escaping_and_limits() {
    let long = format!("Super+Ctrl+{}", "A".repeat(80));
    assert!(ShortcutSpec::parse(&long).is_err());

    assert_eq!(
        ShortcutSpec::default_binding(),
        ShortcutSpec::parse(DEFAULT_SHORTCUT).unwrap()
    );

    let items = vec![
        "/path/with'quote".to_string(),
        r"/path/with\backslash".to_string(),
    ];
    let encoded = format_gvariant_string_list(&items);
    let decoded = parse_gvariant_string_list(&encoded);
    assert_eq!(decoded, items);

    assert_eq!(
        escape_desktop_exec_arg("/home/user/.local/bin/vpn-switcher"),
        "/home/user/.local/bin/vpn-switcher"
    );
    assert_eq!(
        escape_desktop_exec_arg("/home/my user/bin/vpn$switcher\n"),
        "\"/home/my user/bin/vpn\\$switcher\""
    );
}

#[test]
fn warp_json_fallback_detection() {
    assert!(should_fallback_from_json_flag(
        "error: unexpected argument '--json' found"
    ));
    assert!(should_fallback_from_json_flag(
        "error: Found argument '--json' which wasn't expected"
    ));
    assert!(!should_fallback_from_json_flag(
        "Error: Unable to connect to CloudflareWARP daemon."
    ));
}

#[test]
fn state_normalization_is_idempotent_when_last_server_exceeds_cap() {
    let state = SwitcherState {
        last_proton_server: Some("F#6".to_string()),
        recent_proton_servers: vec![
            "A#1".to_string(),
            "B#2".to_string(),
            "C#3".to_string(),
            "D#4".to_string(),
            "E#5".to_string(),
            "F#6".to_string(),
        ],
        last_active_vpn: Some("proton".to_string()),
        shortcut_binding: None,
    };
    let clean = state.normalized();
    assert_eq!(clean.recent_proton_servers.len(), MAX_RECENT_SERVERS);
    assert!(clean.recent_proton_servers.contains(&"F#6".to_string()));
    assert_eq!(clean.clone().normalized(), clean);
}

#[test]
fn shortcut_backend_detection_respects_explicit_desktop_env() {
    let all_tools = |_: &str| true;
    let only_gsettings = |cmd: &str| cmd == "gsettings";
    let only_xfconf = |cmd: &str| cmd == "xfconf-query";
    let only_kwrite6 = |cmd: &str| cmd == "kwriteconfig6";
    let only_kwrite5 = |cmd: &str| cmd == "kwriteconfig5";

    for desktop in ["ubuntu:GNOME", "GNOME", "Budgie:GNOME", "pop:GNOME"] {
        assert_eq!(
            detect_shortcut_backend_with(desktop, only_gsettings, || true),
            ShortcutBackend::Gnome
        );
    }
    assert_eq!(
        detect_shortcut_backend_with("X-Cinnamon", only_gsettings, || true),
        ShortcutBackend::Cinnamon
    );
    assert_eq!(
        detect_shortcut_backend_with("XFCE", only_xfconf, || true),
        ShortcutBackend::Xfce
    );
    assert_eq!(
        detect_shortcut_backend_with("KDE", only_kwrite6, || true),
        ShortcutBackend::Kde
    );
    assert_eq!(
        detect_shortcut_backend_with("KDE", only_kwrite5, || true),
        ShortcutBackend::Kde
    );
    assert_eq!(
        detect_shortcut_backend_with("KDE", only_gsettings, || true),
        ShortcutBackend::Unsupported
    );

    for desktop in ["Hyprland", "sway", "MATE", "LXQt", "COSMIC"] {
        assert_eq!(
            detect_shortcut_backend_with(desktop, all_tools, || true),
            ShortcutBackend::Unsupported
        );
    }

    assert_eq!(
        detect_shortcut_backend_with("", only_gsettings, || true),
        ShortcutBackend::Gnome
    );
    assert_eq!(
        detect_shortcut_backend_with("", only_gsettings, || false),
        ShortcutBackend::Unsupported
    );
}
