use crate::{heos, lan, link, system, ui, wireless};
use std::collections::HashMap;
use std::fs;
use std::io::{self, IsTerminal};
use std::net::{IpAddr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpStream, ToSocketAddrs};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Status {
    bluetooth: Vec<wireless::BluetoothDevice>,
    wifi: Vec<wireless::WifiNetwork>,
    connections: Vec<String>,
    probes: Vec<(String, bool)>,
    sinks: Vec<wireless::Sink>,
    downloads: Vec<Download>,
    speakers: Vec<serde_json::Value>,
    path: link::Discovery,
}

#[derive(Clone, Debug)]
struct Download {
    name: String,
    current: u64,
    total: Option<u64>,
    speed: f64,
}

fn active_connections() -> Vec<String> {
    let output = system::run(
        "nmcli",
        &["-t", "-f", "NAME,TYPE,DEVICE", "con", "show", "--active"],
        Duration::from_secs(8),
    )
    .map(|result| result.stdout)
    .unwrap_or_default();
    output
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.to_string())
        .collect()
}

fn probe(host: &str, port: u16, label: &str) -> (String, bool) {
    probe_with_family(host, port, label, None)
}

fn probe_ipv4(host: &str, port: u16, label: &str) -> (String, bool) {
    probe_with_family(host, port, label, Some(false))
}

fn probe_with_family(host: &str, port: u16, label: &str, ipv6: Option<bool>) -> (String, bool) {
    let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(address)) => vec![SocketAddr::V4(SocketAddrV4::new(address, port))],
        Ok(IpAddr::V6(address)) => vec![SocketAddr::V6(SocketAddrV6::new(address, port, 0, 0))],
        Err(_) => (host, port)
            .to_socket_addrs()
            .map(|addresses| addresses.collect())
            .unwrap_or_default(),
    };
    let ok = addrs
        .into_iter()
        .filter(|address| ipv6.is_none_or(|want_v6| address.is_ipv6() == want_v6))
        .any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(3)).is_ok());
    (label.into(), ok)
}

fn collect_status(refresh_speakers: bool) -> Status {
    let bluetooth = wireless::bluetooth_devices();
    let wifi = wireless::wifi_networks(false);
    let connections = active_connections();
    let probes = vec![
        probe("1.1.1.1", 443, "IPv4 :443"),
        probe("2606:4700:4700::1111", 443, "IPv6 :443"),
        probe_ipv4("archive.org", 443, "IA :443"),
    ];
    let speakers = if refresh_speakers {
        heos::refresh_roster()
    } else {
        heos::cached_roster()
    };
    Status {
        bluetooth,
        wifi,
        connections,
        probes,
        sinks: wireless::sinks(),
        downloads: collect_downloads(),
        speakers,
        path: link::discover(),
    }
}

pub fn run_report() -> Result<i32, String> {
    let data = collect_status(true);
    print_status(&data, false);
    Ok(0)
}

pub fn run_tui() -> Result<i32, String> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("status needs a real TTY (not a pipe).");
        return Ok(2);
    }
    let mut terminal = Tui::begin()?;
    let mut last_refresh = Instant::now() - Duration::from_secs(4);
    let mut data = collect_status(false);
    loop {
        if last_refresh.elapsed() > Duration::from_secs(3) {
            data = collect_status(false);
            last_refresh = Instant::now();
        }
        terminal.draw(&data)?;
        match terminal.read_key(Duration::from_millis(200))? {
            Key::Quit => return Ok(0),
            Key::Refresh => last_refresh = Instant::now() - Duration::from_secs(4),
            Key::Whisper => {
                let _ = wireless::run_weave("whisper", None);
                terminal.message("press any key to return")?;
                terminal.wait_for_key()?;
                last_refresh = Instant::now() - Duration::from_secs(4);
            }
            Key::Listen => {
                let _ = wireless::run_weave("listen", None);
                terminal.message("press any key to return")?;
                terminal.wait_for_key()?;
                last_refresh = Instant::now() - Duration::from_secs(4);
            }
            Key::Scan => {
                interactive_scan(&mut terminal)?;
                last_refresh = Instant::now() - Duration::from_secs(4);
            }
            Key::New => {
                interactive_new(&mut terminal)?;
                last_refresh = Instant::now() - Duration::from_secs(4);
            }
            Key::Remove => {
                interactive_remove(&mut terminal)?;
                last_refresh = Instant::now() - Duration::from_secs(4);
            }
            Key::Restart => {
                interactive_restart(&mut terminal)?;
                last_refresh = Instant::now() - Duration::from_secs(4);
            }
            Key::Other => {}
        }
    }
}

pub fn run_net_diag() -> Result<i32, String> {
    ui::banner("Ether ✦", "net — connectivity across the aether");
    let checks = [
        ("1.1.1.1", 80, "IPv4 :80"),
        ("1.1.1.1", 443, "IPv4 :443"),
        ("2606:4700:4700::1111", 443, "IPv6 :443"),
        ("example.com", 443, "dual-stack web TCP"),
        ("archive.org", 80, "IA :80"),
        ("archive.org", 443, "IA :443"),
    ];
    let mut archive_ok = false;
    for (host, port, label) in checks {
        let (label, ok) = if label.starts_with("IA ") {
            probe_ipv4(host, port, label)
        } else {
            probe(host, port, label)
        };
        println!(
            "  {} {label}",
            if ok {
                ui::paint("✓", ui::OK)
            } else {
                ui::paint("✗", ui::WARN)
            }
        );
        if label == "IA :443" {
            archive_ok = ok;
        }
    }
    println!(
        "  HTTPS example.com: {}",
        if https_probe("https://example.com/") {
            "reachable"
        } else {
            "unavailable"
        }
    );
    let https_ok = https_probe("https://archive.org/advancedsearch.php?q=test&rows=1&output=json");
    println!(
        "  HTTPS archive.org advanced search: {}",
        if https_ok { "reachable" } else { "unavailable" }
    );
    if !archive_ok || !https_ok {
        println!("  archive.org needs IPv4 HTTPS; check the router, ISP path, or phone hotspot.");
    }
    Ok(if https_ok { 0 } else { 1 })
}

fn https_probe(url: &str) -> bool {
    system::run(
        "curl",
        &[
            "--silent",
            "--show-error",
            "--output",
            "/dev/null",
            "--max-time",
            "6",
            "--user-agent",
            "ether/1.2 (faeOS network tool; +https://archive.org)",
            "--write-out",
            "%{http_code}",
            url,
        ],
        Duration::from_secs(8),
    )
    .is_ok_and(|result| result.success && result.stdout.trim().starts_with('2'))
}

pub fn run_about() {
    let lines = [
        "ether — network paths & weaves for faeOS",
        "",
        "whisper ether / listen ether — bluetooth audio routes",
        "ether                      live TUI: bt · wifi · lan",
        "status ether               one-shot report",
        "",
        "ether net                  IPv4/IPv6 reachability",
        "ether link [lan|usb|wifi]  show / select a network path",
        "ether veil [on|off|status] VPN toggle (alias: vpn)",
        "ether bridge               phone hotspot boot fallback",
        "ether ap [on|off|status]   house AP (iw + hostapd; no NetworkManager)",
        "ether speakers             HEOS speaker controls",
    ]
    .map(str::to_string);
    println!(
        "{}",
        ui::box_text(
            &lines,
            "Ether",
            Some("network paths & weaves"),
            ui::term_width()
        )
    );
}

fn print_status(data: &Status, full: bool) {
    println!("{}", render_status(data, full));
}

fn render_status(data: &Status, full: bool) -> String {
    let width = ui::term_width();
    let panel_width = width.saturating_sub(2).clamp(20, 88);
    let mut panels = Vec::new();
    if !full {
        panels.push(ui::box_text(
            &[],
            "Ether",
            Some("status — the aether at a glance"),
            width,
        ));
    }
    panels.extend([
        panel_bluetooth(data, panel_width),
        panel_wifi(data, panel_width),
        panel_lan(data, panel_width),
        panel_downloads(&data.downloads, panel_width),
    ]);
    if full {
        panels.push(ui::box_text(
            &[
                "w whisper · l listen · s scan · n new (wifi · bt · wired lan) · d remove · R restart · r refresh · q quit".into(),
            ],
            "runes",
            None,
            width,
        ));
    }
    panels.join("\n\n")
}

fn panel_bluetooth(data: &Status, width: usize) -> String {
    let mut lines = Vec::new();
    let known: Vec<_> = data
        .bluetooth
        .iter()
        .filter(|device| device.paired || device.connected || wireless::is_known_weave(&device.mac))
        .collect();
    if known.is_empty() {
        lines.push("no devices woven yet — pair one with bluetoothctl".into());
    }
    for device in known {
        let state = if device.connected { "on" } else { "off" };
        let battery = device
            .battery
            .map(|value| format!("  {value}%"))
            .unwrap_or_default();
        lines.push(format!(
            "{} {}  {}  {state}{battery}",
            if device.connected { "▶" } else { "·" },
            device.name,
            device.mac
        ));
    }
    if lines.len() == 1 && data.bluetooth.is_empty() {
        lines.extend([
            "· ANC headphone (unseen)".into(),
            "· JBL Go 3 (unseen)".into(),
        ]);
    }
    ui::box_text(&lines, "bluetooth", None, width)
}

fn panel_wifi(data: &Status, width: usize) -> String {
    let mut networks = data.wifi.clone();
    networks.sort_by_key(|network| std::cmp::Reverse(network.signal));
    let active = networks.iter().position(|network| network.in_use);
    let mut visible = Vec::new();
    if let Some(index) = active {
        visible.push(networks.remove(index));
    }
    visible.extend(
        networks
            .into_iter()
            .take(8usize.saturating_sub(visible.len())),
    );
    let mut lines: Vec<String> = visible
        .iter()
        .map(|network| {
            let bars = "█".repeat(usize::from(network.signal / 20))
                + &"░".repeat(5usize.saturating_sub(usize::from(network.signal / 20)));
            format!(
                "{} {}  {}%  {bars}{}",
                if network.in_use { "▰" } else { "·" },
                if network.ssid.is_empty() {
                    "(hidden)"
                } else {
                    &network.ssid
                },
                network.signal,
                if network.in_use { "  ◀ woven" } else { "" }
            )
        })
        .collect();
    if lines.is_empty() {
        lines.push("no networks in sight".into());
    }
    for connection in &data.connections {
        lines.push(format!("link: {connection}"));
    }
    ui::box_text(&lines, "wifi", None, width)
}

fn panel_lan(data: &Status, width: usize) -> String {
    let mut lines = Vec::new();
    if let Some(route) = &data.path.default {
        let path = data.path.paths.iter().find(|path| path.dev == route.dev);
        lines.push(format!(
            "▶ path: {} · {} · {}",
            path.map(|path| path.label.as_str()).unwrap_or("unmanaged"),
            route.dev,
            path.and_then(|path| path.ips.first())
                .map(String::as_str)
                .unwrap_or("—")
        ));
    }
    if let Some(preferred) = data
        .path
        .selection
        .get("preferred")
        .and_then(serde_json::Value::as_str)
    {
        lines.push(format!("· selected: {preferred}"));
    }
    for path in &data.path.paths {
        if data
            .path
            .default
            .as_ref()
            .is_some_and(|route| route.dev == path.dev)
        {
            continue;
        }
        lines.push(format!(
            "· {} {} {}",
            path.label,
            path.dev,
            if path.usable { "usable" } else { "down" }
        ));
    }
    if !data.path.paths.is_empty() || data.path.default.is_some() {
        lines.push(String::new());
    }
    for (label, ok) in &data.probes {
        lines.push(format!("{} {label}", if *ok { "✓" } else { "✗" }));
    }
    if let Some(sink) = data.sinks.iter().find(|sink| sink.is_default) {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("default sink: {} (sink {})", sink.name, sink.id));
    }
    if !data.speakers.is_empty() && !lines.is_empty() {
        lines.push(String::new());
    }
    for speaker in &data.speakers {
        let name = speaker
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let model = speaker
            .get("model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let ip = speaker
            .get("ip")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let state = speaker
            .get("state")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        lines.push(format!("· {name}  {model}  {ip}  {state}"));
    }
    ui::box_text(&lines, "lan · weave", None, width)
}

fn collect_downloads() -> Vec<Download> {
    let dirs = [
        system::home_path(&[".local", "share", "pixie", "models"]),
        system::home_path(&["Downloads"]),
        "/var/cache/pacman/pkg".into(),
        "/tmp".into(),
    ];
    let mut groups: HashMap<String, u64> = HashMap::new();
    for dir in &dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".size") || name.ends_with(".aria2") || name.ends_with(".lock") {
                continue;
            }
            let Some(base) = download_base(&name) else {
                continue;
            };
            if base == name
                && !entry
                    .path()
                    .with_file_name(format!("{name}.aria2"))
                    .exists()
            {
                continue;
            }
            *groups.entry(base).or_default() += metadata.len();
        }
    }
    let mut downloads = Vec::new();
    let history = DOWNLOAD_HISTORY.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    if let Ok(mut history) = history.lock() {
        let complete: Vec<_> = groups
            .iter()
            .filter_map(|(name, _)| {
                let total = find_size_sidecar(name)?;
                complete_file_exists(name, total, &dirs).then_some(name.clone())
            })
            .collect();
        for name in complete {
            groups.remove(&name);
        }
        for (name, current) in &groups {
            let total = find_size_sidecar(name);
            let speed = history
                .get(name)
                .and_then(|(previous, size)| {
                    let elapsed = now.duration_since(*previous).as_secs_f64();
                    (elapsed > 0.0 && elapsed < 30.0)
                        .then(|| current.saturating_sub(*size) as f64 / elapsed)
                })
                .unwrap_or(0.0);
            history.insert(name.clone(), (now, *current));
            downloads.push(Download {
                name: name.clone(),
                current: *current,
                total,
                speed,
            });
        }
        history.retain(|name, _| groups.contains_key(name));
    }
    downloads.sort_by_key(|download| std::cmp::Reverse(download.current));
    downloads
}

static DOWNLOAD_HISTORY: OnceLock<Mutex<HashMap<String, (Instant, u64)>>> = OnceLock::new();

fn download_base(name: &str) -> Option<String> {
    if let Some((base, suffix)) = name.rsplit_once(".part") {
        if suffix.is_empty() || suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(base.into());
        }
    }
    None
}

fn find_size_sidecar(name: &str) -> Option<u64> {
    let dirs = [
        system::home_path(&[".local", "share", "pixie", "models"]),
        system::home_path(&["Downloads"]),
        "/var/cache/pacman/pkg".into(),
        "/tmp".into(),
    ];
    dirs.iter()
        .filter_map(|dir| fs::read_to_string(dir.join(format!("{name}.size"))).ok())
        .find_map(|value| value.trim().parse().ok())
}

fn complete_file_exists(name: &str, total: u64, dirs: &[std::path::PathBuf]) -> bool {
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let filename = entry.file_name().to_string_lossy().to_string();
            if filename.ends_with(".size")
                || filename.ends_with(".aria2")
                || filename.ends_with(".lock")
                || filename.ends_with(".part")
                || filename.ends_with(".tmp")
                || filename.ends_with(".incomplete")
                || filename.ends_with(".crdownload")
                || filename.ends_with(".download")
            {
                continue;
            }
            if filename == name
                && entry.metadata().is_ok_and(|metadata| {
                    metadata.is_file() && metadata.len().abs_diff(total) <= 1024
                })
            {
                return true;
            }
        }
    }
    false
}

fn panel_downloads(downloads: &[Download], width: usize) -> String {
    let lines: Vec<String> = if downloads.is_empty() {
        vec!["nothing being conjured".into()]
    } else {
        downloads
            .iter()
            .map(|item| {
                let speed = if item.speed >= 1_000_000.0 {
                    format!("{:.1} MB/s", item.speed / 1_000_000.0)
                } else {
                    format!("{:.0} KB/s", item.speed / 1_000.0)
                };
                if let Some(total) = item.total.filter(|total| *total > 0) {
                    let progress = (item.current as f64 / total as f64).min(1.0);
                    let bar_width = (width.saturating_sub(2 + item.name.len() + 32)).clamp(8, 24);
                    let filled = (bar_width as f64 * progress) as usize;
                    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(bar_width - filled));
                    format!("✦ {} {bar} {:3.0}% {speed}", item.name, progress * 100.0)
                } else {
                    format!("✦ {} {} · {speed}", item.name, human_bytes(item.current))
                }
            })
            .collect()
    };
    ui::box_text(&lines, "conjuring", None, width)
}

fn human_bytes(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if size < 1024.0 || unit == "GB" {
            return if unit == "B" {
                format!("{size:.0}{unit}")
            } else {
                format!("{size:.1}{unit}")
            };
        }
        size /= 1024.0;
    }
    format!("{bytes}B")
}

enum Key {
    Quit,
    Refresh,
    Whisper,
    Listen,
    Scan,
    New,
    Remove,
    Restart,
    Other,
}

struct Tui;

impl Tui {
    fn begin() -> Result<Self, String> {
        crossterm::terminal::enable_raw_mode().map_err(|error| error.to_string())?;
        use crossterm::{
            execute,
            terminal::{Clear, ClearType, EnterAlternateScreen},
        };
        if let Err(error) = execute!(io::stdout(), EnterAlternateScreen, Clear(ClearType::All)) {
            let _ = crossterm::terminal::disable_raw_mode();
            return Err(error.to_string());
        }
        Ok(Self)
    }

    fn draw(&mut self, data: &Status) -> Result<(), String> {
        self.write_screen(&render_status(data, true))
    }

    fn write_screen(&mut self, text: &str) -> Result<(), String> {
        use crossterm::{
            cursor::MoveTo,
            execute,
            terminal::{Clear, ClearType},
        };
        use std::io::Write;
        let mut stdout = io::stdout();
        execute!(stdout, MoveTo(0, 0), Clear(ClearType::All)).map_err(|error| error.to_string())?;
        stdout
            .write_all(ui::tui_line_endings(text).as_bytes())
            .map_err(|error| error.to_string())?;
        stdout.flush().map_err(|error| error.to_string())
    }

    fn read_key(&mut self, timeout: Duration) -> Result<Key, String> {
        use crossterm::event::{self, Event, KeyCode};
        if !event::poll(timeout).map_err(|error| error.to_string())? {
            return Ok(Key::Other);
        }
        match event::read().map_err(|error| error.to_string())? {
            Event::Key(key) => Ok(match key.code {
                KeyCode::Char('q' | 'Q') | KeyCode::Esc => Key::Quit,
                KeyCode::Char('c')
                    if key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
                {
                    Key::Quit
                }
                KeyCode::Char('r') => Key::Refresh,
                KeyCode::Char('w' | 'W') => Key::Whisper,
                KeyCode::Char('l' | 'L') => Key::Listen,
                KeyCode::Char('s' | 'S') => Key::Scan,
                KeyCode::Char('n' | 'N') => Key::New,
                KeyCode::Char('d' | 'D') => Key::Remove,
                KeyCode::Char('R') => Key::Restart,
                _ => Key::Other,
            }),
            _ => Ok(Key::Other),
        }
    }

    fn message(&mut self, text: &str) -> Result<(), String> {
        self.write_screen(&ui::box_text(
            &text.lines().map(str::to_string).collect::<Vec<_>>(),
            "Ether",
            Some("message"),
            ui::term_width(),
        ))
    }

    fn choose(&mut self, title: &str, items: &[String]) -> Result<Option<usize>, String> {
        if items.is_empty() {
            self.message("nothing to choose")?;
            self.wait_for_key()?;
            return Ok(None);
        }
        let mut selected = 0usize;
        loop {
            let mut lines: Vec<String> = title.lines().map(str::to_string).collect();
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.extend(items.iter().enumerate().map(|(index, item)| {
                format!(
                    "{} {item}",
                    if selected == index {
                        ui::selection_marker()
                    } else {
                        " "
                    }
                )
            }));
            lines.push("↑/↓ or j/k move · enter choose · esc cancel".into());
            self.write_screen(&ui::box_text(
                &lines,
                "Ether",
                Some("choose"),
                ui::term_width(),
            ))?;
            use crossterm::event::{self, Event, KeyCode};
            if let Event::Key(key) = event::read().map_err(|error| error.to_string())? {
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => selected = selected.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        selected = (selected + 1).min(items.len() - 1)
                    }
                    KeyCode::Enter => return Ok(Some(selected)),
                    KeyCode::Esc | KeyCode::Char('q') => return Ok(None),
                    _ => {}
                }
            }
        }
    }

    fn input(&mut self, prompt: &str, secret: bool) -> Result<Option<String>, String> {
        use crossterm::event::{self, Event, KeyCode};
        let mut value = String::new();
        loop {
            let shown = if secret {
                "•".repeat(value.chars().count())
            } else {
                value.clone()
            };
            let lines = vec![
                prompt.to_string(),
                String::new(),
                shown,
                String::new(),
                "enter confirm · esc cancel".into(),
            ];
            self.write_screen(&ui::box_text(
                &lines,
                "Ether",
                Some("input"),
                ui::term_width(),
            ))?;
            if let Event::Key(key) = event::read().map_err(|error| error.to_string())? {
                match key.code {
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Enter => return Ok(Some(value)),
                    KeyCode::Backspace => {
                        value.pop();
                    }
                    KeyCode::Char(character)
                        if !key
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        value.push(character)
                    }
                    _ => {}
                }
            }
        }
    }

    fn wait_for_key(&mut self) -> Result<(), String> {
        use crossterm::event::{self, Event};
        loop {
            if let Event::Key(_) = event::read().map_err(|error| error.to_string())? {
                break;
            }
        }
        Ok(())
    }
}

fn choose_action(tui: &mut Tui, title: &str, items: &[&str]) -> Result<Option<usize>, String> {
    tui.choose(
        title,
        &items
            .iter()
            .map(|item| (*item).to_string())
            .collect::<Vec<_>>(),
    )
}

fn interactive_scan(tui: &mut Tui) -> Result<(), String> {
    let Some(choice) = choose_action(
        tui,
        "scan the aether",
        &["bluetooth voices", "wifi airwaves"],
    )?
    else {
        return Ok(());
    };
    match choice {
        0 => interactive_pair(tui)?,
        1 => interactive_connect(tui)?,
        _ => {}
    }
    Ok(())
}

fn interactive_pair(tui: &mut Tui) -> Result<(), String> {
    let devices = wireless::scan_bluetooth_top5();
    let labels: Vec<_> = devices
        .iter()
        .map(|(mac, name)| format!("{name}  {mac}"))
        .collect();
    let Some(selected) = tui.choose("bluetooth · top 5", &labels)? else {
        return Ok(());
    };
    if tui.choose(
        &format!("pair with {}?", devices[selected].1),
        &["pair and trust".into(), "cancel".into()],
    )? == Some(0)
    {
        let message = match wireless::pair_bluetooth(&devices[selected].0) {
            Ok(()) => format!("paired with {}", devices[selected].1),
            Err(error) => error,
        };
        tui.message(&message)?;
        tui.wait_for_key()?;
    }
    Ok(())
}

fn interactive_connect(tui: &mut Tui) -> Result<(), String> {
    let networks = wireless::scan_wifi_top5();
    let labels: Vec<_> = networks
        .iter()
        .map(|network| {
            format!(
                "{}  {}%  {}",
                if network.ssid.is_empty() {
                    "(hidden)"
                } else {
                    &network.ssid
                },
                network.signal,
                if network.security.is_empty() {
                    "open"
                } else {
                    &network.security
                }
            )
        })
        .collect();
    let Some(selected) = tui.choose("wifi · top 5", &labels)? else {
        return Ok(());
    };
    let network = &networks[selected];
    let password = if network.security.is_empty() {
        None
    } else {
        let Some(password) = tui.input(&format!("password for {}:", network.ssid), true)? else {
            return Ok(());
        };
        Some(password)
    };
    let message = match wireless::connect_wifi(network, password.as_deref()) {
        Ok(()) => format!("woven into {}", network.ssid),
        Err(error) => error,
    };
    tui.message(&message)?;
    tui.wait_for_key()
}

fn interactive_new(tui: &mut Tui) -> Result<(), String> {
    let Some(choice) = choose_action(
        tui,
        "weave a new thread",
        &[
            "wifi network",
            "bluetooth device",
            "wired LAN / static IPv4",
        ],
    )?
    else {
        return Ok(());
    };
    match choice {
        0 => interactive_connect(tui),
        1 => interactive_pair(tui),
        _ => interactive_new_lan(tui),
    }
}

fn input_lan_value(
    tui: &mut Tui,
    prompt: &str,
    validate: impl Fn(&str) -> Result<(), String>,
) -> Result<Option<String>, String> {
    loop {
        let Some(value) = tui.input(prompt, false)? else {
            return Ok(None);
        };
        match validate(&value) {
            Ok(()) => return Ok(Some(value)),
            Err(error) => {
                tui.message(&error)?;
                tui.wait_for_key()?;
            }
        }
    }
}

fn interactive_new_lan(tui: &mut Tui) -> Result<(), String> {
    let paths: Vec<_> = link::discover()
        .paths
        .into_iter()
        .filter(|path| {
            matches!(path.kind.as_str(), "lan" | "usb")
                && !path.dev.to_ascii_lowercase().contains("tailscale")
        })
        .collect();
    let labels: Vec<_> = paths
        .iter()
        .map(|path| {
            format!(
                "{}  {}  {}",
                path.label,
                path.dev,
                path.ips.first().map(String::as_str).unwrap_or("—")
            )
        })
        .collect();
    let Some(selected) = tui.choose("wired paths", &labels)? else {
        return Ok(());
    };
    let path = &paths[selected];
    let Some(address) = input_lan_value(tui, "static IPv4 address (CIDR):", |value| {
        lan::parse_cidr(value).map(|_| ())
    })?
    else {
        return Ok(());
    };
    let Some(gateway) = input_lan_value(tui, "gateway (blank to skip):", |value| {
        lan::parse_gateway(value).map(|_| ())
    })?
    else {
        return Ok(());
    };
    let Some(dns) = input_lan_value(
        tui,
        "DNS servers (comma or space separated; blank to skip):",
        |value| lan::parse_dns(value).map(|_| ()),
    )?
    else {
        return Ok(());
    };

    let parsed_address = lan::parse_cidr(&address)?;
    let parsed_gateway = lan::parse_gateway(&gateway)?;
    let parsed_dns = lan::parse_dns(&dns)?;
    let profile = lan::profile_content(
        &path.dev,
        &parsed_address,
        parsed_gateway.as_deref(),
        &parsed_dns,
    );
    let preview = format!(
        "interface: {}\nprofile: {}\n\n{}\nApplying will require sudo; the interface may briefly disconnect.",
        path.dev,
        lan::profile_filename(&path.dev),
        profile.trim_end()
    );
    if tui.choose(&preview, &["apply profile".into(), "cancel".into()])? != Some(0) {
        return Ok(());
    }
    let Some(password) = tui.input("sudo password (to write the network profile):", true)? else {
        return Ok(());
    };
    let result = lan::apply_profile(&path.dev, &address, &gateway, &dns, &password);
    tui.message(&result.unwrap_or_else(|error| error))?;
    tui.wait_for_key()
}

fn interactive_remove(tui: &mut Tui) -> Result<(), String> {
    let Some(choice) = choose_action(
        tui,
        "unravel a thread",
        &["bluetooth device", "wifi connection", "wired LAN profile"],
    )?
    else {
        return Ok(());
    };
    match choice {
        0 => {
            let devices = wireless::paired_bluetooth();
            let labels: Vec<_> = devices
                .iter()
                .map(|device| format!("{}  {}", device.name, device.mac))
                .collect();
            let Some(selected) = tui.choose("paired bluetooth", &labels)? else {
                return Ok(());
            };
            if tui.choose(
                &format!("unravel {}? (unpair + forget)", devices[selected].name),
                &["yes, remove".into(), "cancel".into()],
            )? == Some(0)
            {
                let result = wireless::remove_bluetooth(&devices[selected].mac);
                tui.message(
                    &result
                        .map(|()| format!("unravelled {}", devices[selected].name))
                        .unwrap_or_else(|error| error),
                )?;
                tui.wait_for_key()?;
            }
        }
        1 => {
            let connections = wireless::saved_wifi_connections();
            let Some(selected) = tui.choose("saved wifi connections", &connections)? else {
                return Ok(());
            };
            let name = &connections[selected];
            if tui.choose(
                &format!("forget {name}? (deletes saved connection)"),
                &["yes, forget".into(), "cancel".into()],
            )? == Some(0)
            {
                let result = wireless::remove_wifi_connection(name);
                tui.message(
                    &result
                        .map(|()| format!("forgot {name}"))
                        .unwrap_or_else(|error| error),
                )?;
                tui.wait_for_key()?;
            }
        }
        2 => {
            interactive_remove_lan(tui)?;
        }
        _ => {}
    }
    Ok(())
}

fn interactive_remove_lan(tui: &mut Tui) -> Result<(), String> {
    let profiles = lan::managed_profiles();
    let labels: Vec<_> = profiles
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    let Some(selected) = tui.choose("ether-woven LAN profiles", &labels)? else {
        return Ok(());
    };
    let path = &profiles[selected];
    let prompt = format!(
        "Remove {}? The interface may fall back to DHCP.",
        path.display()
    );
    if tui.choose(&prompt, &["remove profile".into(), "cancel".into()])? != Some(0) {
        return Ok(());
    }
    let Some(password) = tui.input("sudo password (to remove the profile):", true)? else {
        return Ok(());
    };
    let result = lan::remove_profile(path, &password, true);
    tui.message(&result.unwrap_or_else(|error| error))?;
    tui.wait_for_key()
}

fn interactive_restart(tui: &mut Tui) -> Result<(), String> {
    let choices = [
        "bluetooth · soft",
        "bluetooth · full (sudo)",
        "wifi · soft",
        "wifi · full (sudo)",
    ];
    let Some(choice) = choose_action(tui, "stir the sleeping powers", &choices)? else {
        return Ok(());
    };
    let target = if choice < 2 { "bluetooth" } else { "wifi" };
    let message = if choice % 2 == 0 {
        let confirm = tui.choose(
            &format!("restart {target} softly?"),
            &["yes, restart".into(), "cancel".into()],
        )? == Some(0);
        if !confirm {
            return Ok(());
        }
        wireless::restart_soft(target).map(|()| format!("{target} folded and refolded"))
    } else {
        let service = if target == "bluetooth" {
            "bluetooth"
        } else {
            "NetworkManager"
        };
        if tui.choose(
            &format!("restart {service}? Network access may briefly drop."),
            &["yes, restart".into(), "cancel".into()],
        )? != Some(0)
        {
            return Ok(());
        }
        let Some(password) = tui.input("sudo password:", true)? else {
            return Ok(());
        };
        wireless::restart_service(service, &password)
            .map(|()| format!("{service} stirred back to life"))
    };
    tui.message(&message.unwrap_or_else(|error| error))?;
    tui.wait_for_key()
}

impl Drop for Tui {
    fn drop(&mut self) {
        use crossterm::{
            execute,
            terminal::{disable_raw_mode, LeaveAlternateScreen},
        };
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_status() -> Status {
        Status {
            bluetooth: Vec::new(),
            wifi: Vec::new(),
            connections: Vec::new(),
            probes: Vec::new(),
            sinks: Vec::new(),
            downloads: Vec::new(),
            speakers: Vec::new(),
            path: link::Discovery::default(),
        }
    }

    #[test]
    fn live_dashboard_matches_card_layout_and_report_keeps_title() {
        let data = empty_status();
        let report = render_status(&data, false);
        let live = render_status(&data, true);

        assert!(report.contains("status"));
        assert!(!live.contains("status — the aether at a glance"));
        assert!(live.contains("runes"));
        assert!(live.contains("w whisper"));
        assert!(live.contains("\n\n"));
    }

    #[test]
    fn download_suffixes_are_grouped() {
        assert_eq!(
            download_base("model.gguf.part3").as_deref(),
            Some("model.gguf")
        );
        assert_eq!(
            download_base("model.gguf.part").as_deref(),
            Some("model.gguf")
        );
        assert_eq!(download_base("model.gguf.tmp"), None);
        assert_eq!(download_base("ordinary.txt"), None);
    }

    #[test]
    fn byte_labels_are_readable() {
        assert_eq!(human_bytes(1024), "1.0KB");
        assert_eq!(human_bytes(0), "0B");
    }
}
