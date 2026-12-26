use crate::{system, ui};
use std::fs;
use std::time::Duration;

const WEAVES: [(&str, &str, &str); 2] = [
    ("whisper", "8F:E4:19:50:23:F9", "ANC headphone"),
    ("listen", "70:99:1C:D0:40:E4", "JBL Go 3"),
];

pub fn is_known_weave(mac: &str) -> bool {
    WEAVES
        .iter()
        .any(|(_, known, _)| known.eq_ignore_ascii_case(mac))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    pub trusted: bool,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiNetwork {
    pub in_use: bool,
    pub ssid: String,
    pub security: String,
    pub signal: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sink {
    pub id: u32,
    pub name: String,
    pub is_default: bool,
}

fn run(program: &str, args: &[&str], timeout: u64) -> Result<system::CmdOutput, String> {
    system::run(program, args, Duration::from_secs(timeout))
}

fn output(program: &str, args: &[&str], timeout: u64) -> String {
    run(program, args, timeout)
        .map(|result| format!("{}{}", result.stdout, result.stderr))
        .unwrap_or_default()
}

pub fn bluetooth_devices() -> Vec<BluetoothDevice> {
    let devices = output("bluetoothctl", &["devices"], 8);
    devices
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix("Device ")?;
            let (mac, name) = rest.split_once(' ')?;
            if mac.matches(':').count() != 5 {
                return None;
            }
            let details = output("bluetoothctl", &["info", mac], 5);
            let mut device = BluetoothDevice {
                mac: mac.into(),
                name: name.into(),
                ..BluetoothDevice::default()
            };
            for field in details.lines().map(str::trim) {
                if let Some(value) = field.strip_prefix("Connected: ") {
                    device.connected = value == "yes";
                } else if let Some(value) = field.strip_prefix("Paired: ") {
                    device.paired = value == "yes";
                } else if let Some(value) = field.strip_prefix("Trusted: ") {
                    device.trusted = value == "yes";
                } else if field.contains("Battery Percentage:") {
                    if let Some(raw) = field
                        .rsplit(':')
                        .next()
                        .and_then(|v| v.split_whitespace().next())
                    {
                        device.battery = raw
                            .strip_prefix("0x")
                            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                            .or_else(|| raw.parse().ok());
                    }
                }
            }
            Some(device)
        })
        .collect()
}

pub fn wifi_networks(rescan: bool) -> Vec<WifiNetwork> {
    if rescan {
        let _ = run("nmcli", &["device", "wifi", "rescan"], 10);
    }
    let fields = if rescan {
        "IN-USE,SSID,SECURITY,SIGNAL"
    } else {
        "IN-USE,SSID,SIGNAL"
    };
    let result = match run("nmcli", &["-t", "-f", fields, "device", "wifi", "list"], 10) {
        Ok(result) => result.stdout,
        Err(_) => return Vec::new(),
    };
    parse_wifi(&result, rescan)
}

fn parse_wifi(text: &str, include_security: bool) -> Vec<WifiNetwork> {
    let mut networks: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let parts: Vec<_> = line.split(':').collect();
            if parts.len() < if include_security { 4 } else { 3 } {
                return None;
            }
            Some(WifiNetwork {
                in_use: parts[0] == "*",
                ssid: parts[1].to_string(),
                security: if include_security {
                    parts[2].to_string()
                } else {
                    String::new()
                },
                signal: parts[if include_security { 3 } else { 2 }]
                    .parse()
                    .unwrap_or(0),
            })
        })
        .collect();
    networks.sort_by_key(|network| std::cmp::Reverse(network.signal));
    networks
}

pub fn sinks() -> Vec<Sink> {
    let result = match run("wpctl", &["status"], 8) {
        Ok(result) => result.stdout,
        Err(_) => return Vec::new(),
    };
    result
        .lines()
        .filter_map(|line| {
            if !line.contains("[vol:") {
                return None;
            }
            let head = line.split("[vol:").next().unwrap_or("");
            let is_default = head.contains('*');
            let trimmed = head.trim();
            let dot = trimmed.find('.')?;
            let id = trimmed[..dot].trim().parse().ok()?;
            Some(Sink {
                id,
                name: trimmed[dot + 1..].trim().to_string(),
                is_default,
            })
        })
        .collect()
}

fn bt_connected(mac: &str) -> bool {
    output("bluetoothctl", &["info", mac], 5).contains("Connected: yes")
}

pub fn run_weave(verb: &str, token: Option<&str>) -> i32 {
    if token.is_some_and(|value| !value.is_empty() && value != "ether") {
        println!(
            "{}",
            ui::box_text(
                &[
                    format!("no such weave — {}", token.unwrap_or_default()),
                    "the ether only answers to: whisper / listen / status".into()
                ],
                "Ether",
                None,
                ui::term_width(),
            )
        );
        return 1;
    }
    let Some((_, mac, name)) = WEAVES.iter().find(|(key, _, _)| *key == verb) else {
        eprintln!("unknown audio weave: {verb}");
        return 2;
    };
    let mut message = String::new();
    let mut ok = true;
    if !bt_connected(mac) {
        let result = output("bluetoothctl", &["connect", mac], 30);
        if result.contains("Failed to connect") {
            ok = false;
            message =
                format!("could not reach the {verb}ing one — is it powered on?\n  ({name}  {mac})");
        }
    }
    if ok {
        for (_, other, _) in WEAVES.iter().filter(|(key, _, _)| *key != verb) {
            if bt_connected(other) {
                let _ = run("bluetoothctl", &["disconnect", other], 10);
            }
        }
        let sink = sinks().into_iter().find(|sink| {
            sink.name == *name || sink.name.contains(name) || name.contains(&sink.name)
        });
        if let Some(sink) = sink {
            let _ = run("wpctl", &["set-default", &sink.id.to_string()], 10);
            message = if verb == "whisper" {
                format!(
                    "A quiet whisper threads through the ether — {name} (sink {})",
                    sink.id
                )
            } else {
                format!("The ether bends to listen — {name} (sink {})", sink.id)
            };
        } else {
            ok = false;
            message = format!("sink '{name}' not found in pipewire — is the weave alive?");
        }
    }
    println!(
        "{}",
        ui::box_text(&[message], "Ether", None, ui::term_width())
    );
    if ok {
        0
    } else {
        1
    }
}

fn nmcli(args: &[&str], timeout: u64) -> Result<system::CmdOutput, String> {
    run("nmcli", args, timeout)
}

pub fn run_veil(action: &str, name: Option<&str>) -> i32 {
    let profiles = match nmcli(&["-t", "-f", "NAME,TYPE", "con", "show"], 20) {
        Ok(output) => parse_nm_connections(&output.stdout)
            .into_iter()
            .filter(|(_, kind)| kind.to_ascii_lowercase().contains("vpn"))
            .collect::<Vec<_>>(),
        Err(error) => {
            eprintln!("could not list VPN profiles: {error}");
            return 1;
        }
    };
    if profiles.is_empty() {
        ui::banner("Ether ✦", "veil — no VPN woven yet");
        println!("No VPN connection is woven into NetworkManager yet.\n  then: ether veil on / off / status");
        return 0;
    }
    let active = nmcli(&["-t", "-f", "NAME", "con", "show", "--active"], 20)
        .map(|output| {
            output
                .stdout
                .lines()
                .map(str::to_string)
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    let wanted = name.unwrap_or(&profiles[0].0);
    if !profiles.iter().any(|(profile, _)| profile == wanted) {
        eprintln!("no such VPN weave: {wanted}");
        return 1;
    }
    let action = match action {
        "raise" | "up" => "on",
        "lower" | "down" => "off",
        "check" => "status",
        other => other,
    };
    if action == "status" {
        ui::banner("Ether ✦", "veil — status");
        for (profile, kind) in profiles {
            let on = active.contains(&profile);
            println!(
                "  {}  {profile}  ({kind})  {}",
                if on { "✓" } else { "·" },
                if on { "woven" } else { "drawn" }
            );
        }
        return 0;
    }
    let action = if action == "toggle" {
        if active.contains(wanted) {
            "off"
        } else {
            "on"
        }
    } else {
        action
    };
    if !matches!(action, "on" | "off") {
        eprintln!("unknown veil action: {action}");
        return 2;
    }
    if (action == "on") == active.contains(wanted) {
        println!(
            "{}",
            if action == "on" {
                format!("the veil already rises — {wanted}")
            } else {
                format!("the veil already falls — {wanted} is down")
            }
        );
        return 0;
    }
    match nmcli(&["con", action, wanted], 90) {
        Ok(output) if output.success => {
            println!(
                "{}",
                if action == "on" {
                    format!("the veil rises — {wanted}")
                } else {
                    format!("the veil falls — {wanted}")
                }
            );
            0
        }
        Ok(output) => {
            let message = output
                .stderr
                .lines()
                .last()
                .or_else(|| output.stdout.lines().last())
                .unwrap_or("command failed");
            eprintln!("could not {action} {wanted}: {message}");
            1
        }
        Err(error) => {
            eprintln!("could not {action} {wanted}: {error}");
            1
        }
    }
}

fn parse_nm_connections(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (name, kind) = line.rsplit_once(':')?;
            Some((name.into(), kind.into()))
        })
        .collect()
}

fn load_hotspot() -> (String, String) {
    let mut values = std::collections::HashMap::new();
    for path in [
        system::home_path(&[".config", "ether", "netherweave.env"]),
        system::home_path(&[".config", "pixie", "netherweave.env"]),
    ] {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, raw)) = line.split_once('=') {
                values
                    .entry(key.trim().to_string())
                    .or_insert_with(|| raw.trim().trim_matches(['\'', '"']).to_string());
            }
        }
    }
    for (key, env) in [
        ("ETHER_NETHER_SSID", "ETHER_NETHER_SSID"),
        ("ETHER_NETHER_PSK", "ETHER_NETHER_PSK"),
        ("ETHER_NETHER_CON", "ETHER_NETHER_CON"),
    ] {
        if let Ok(value) = std::env::var(env) {
            values.insert(key.into(), value);
        }
    }
    let ssid = values.get("ETHER_NETHER_SSID").cloned().unwrap_or_default();
    let connection = values
        .get("ETHER_NETHER_CON")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| ssid.clone());
    (connection, ssid)
}

pub fn run_bridge(quiet: bool) -> i32 {
    if system::which("nmcli").is_none() {
        if !quiet {
            eprintln!("nmcli is not installed");
        }
        return 1;
    }
    let (connection, _) = load_hotspot();
    if connection.is_empty() {
        if !quiet {
            eprintln!("no hotspot configured — nothing to weave");
        }
        return 1;
    }
    let active = match nmcli(&["-t", "-f", "NAME,TYPE", "con", "show", "--active"], 20) {
        Ok(output) => output.stdout,
        Err(error) => {
            if !quiet {
                eprintln!("could not read active connections: {error}");
            }
            return 1;
        }
    };
    let has_real = active.lines().any(|line| {
        let line = line.trim();
        !(line.ends_with(":loopback") || line.ends_with(":lo") || line.is_empty())
    });
    if has_real {
        return 0;
    }
    if !quiet {
        eprintln!("no real link up — bridging to phone hotspot ({connection})…");
    }
    match nmcli(&["con", "up", &connection], 90) {
        Ok(output) if output.success => {
            if !quiet {
                eprintln!("tether bound.");
            }
            0
        }
        Ok(output) => {
            if !quiet {
                eprintln!("bridge failed: {}", output.stderr.trim());
            }
            1
        }
        Err(error) => {
            if !quiet {
                eprintln!("bridge failed: {error}");
            }
            1
        }
    }
}

pub fn scan_wifi_top5() -> Vec<WifiNetwork> {
    wifi_networks(true).into_iter().take(5).collect()
}

pub fn scan_bluetooth_top5() -> Vec<(String, String)> {
    let output = match run("bluetoothctl", &["--timeout", "12", "scan", "on"], 20) {
        Ok(output) => output.stdout,
        Err(_) => return Vec::new(),
    };
    parse_scan_devices(&output)
}

fn parse_scan_devices(output: &str) -> Vec<(String, String)> {
    let mut devices = Vec::new();
    for line in output.lines() {
        let Some((_, rest)) = line.split_once("[NEW]") else {
            continue;
        };
        let Some(rest) = rest.trim().strip_prefix("Device ") else {
            continue;
        };
        let Some((mac, name)) = rest.split_once(' ') else {
            continue;
        };
        if mac.matches(':').count() != 5 || devices.iter().any(|(known, _)| known == mac) {
            continue;
        }
        devices.push((
            mac.to_string(),
            if name.trim().is_empty() {
                mac.to_string()
            } else {
                name.trim().to_string()
            },
        ));
        if devices.len() >= 5 {
            break;
        }
    }
    devices
}

pub fn pair_bluetooth(mac: &str) -> Result<(), String> {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    use std::io::{Read, Write};
    let system = native_pty_system();
    let pair = system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())?;
    let mut child = pair
        .slave
        .spawn_command(CommandBuilder::new("bluetoothctl"))
        .map_err(|error| error.to_string())?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| error.to_string())?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|error| error.to_string())?;
    unsafe {
        let fd = pair
            .master
            .as_raw_fd()
            .ok_or("PTY master has no file descriptor")?;
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
    let result = (|| {
        writer
            .write_all(format!("agent NoInputNoOutput\ndefault-agent\npair {mac}\n").as_bytes())
            .map_err(|error| error.to_string())?;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut transcript = String::new();
        let mut chunk = [0u8; 1024];
        loop {
            if std::time::Instant::now() >= deadline {
                break Err("pairing timed out".to_string());
            }
            match reader.read(&mut chunk) {
                Ok(count) if count > 0 => {
                    transcript.push_str(&String::from_utf8_lossy(&chunk[..count]));
                    if transcript.contains("Confirm passkey") {
                        writer
                            .write_all(b"yes\n")
                            .map_err(|error| error.to_string())?;
                        transcript.clear();
                    }
                    if transcript.contains("Pairing successful")
                        || transcript.contains("already paired")
                    {
                        break Ok(());
                    }
                    if transcript.contains("Failed") || transcript.contains("not available") {
                        break Err(transcript
                            .lines()
                            .last()
                            .unwrap_or("pairing failed")
                            .to_string());
                    }
                    if transcript.len() > 4096 {
                        transcript.drain(..2048);
                    }
                }
                Ok(_) => break Err("bluetoothctl closed during pairing".into()),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => break Err(error.to_string()),
            }
            if child
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_some()
            {
                break Err("bluetoothctl exited before pairing completed".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })();
    let _ = writer.write_all(b"quit\n");
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result?;
    let _ = run("bluetoothctl", &["trust", mac], 10);
    Ok(())
}

pub fn paired_bluetooth() -> Vec<BluetoothDevice> {
    bluetooth_devices()
        .into_iter()
        .filter(|device| device.paired)
        .collect()
}

pub fn remove_bluetooth(mac: &str) -> Result<(), String> {
    let output = run("bluetoothctl", &["remove", mac], 10)?;
    if output.success || output.stdout.contains("not available") {
        Ok(())
    } else {
        Err(output
            .stderr
            .lines()
            .last()
            .or_else(|| output.stdout.lines().last())
            .unwrap_or("could not remove Bluetooth device")
            .to_string())
    }
}

pub fn saved_wifi_connections() -> Vec<String> {
    let output = match nmcli(&["-t", "-f", "NAME,TYPE", "con", "show"], 20) {
        Ok(output) => output.stdout,
        Err(_) => return Vec::new(),
    };
    output
        .lines()
        .filter_map(|line| {
            let (name, kind) = line.rsplit_once(':')?;
            kind.to_ascii_lowercase()
                .contains("wireless")
                .then(|| name.to_string())
        })
        .collect()
}

pub fn remove_wifi_connection(name: &str) -> Result<(), String> {
    let output = nmcli(&["con", "delete", name], 20)?;
    if output.success {
        Ok(())
    } else {
        Err(output
            .stderr
            .lines()
            .last()
            .or_else(|| output.stdout.lines().last())
            .unwrap_or("could not delete connection")
            .to_string())
    }
}

pub fn connect_wifi(network: &WifiNetwork, password: Option<&str>) -> Result<(), String> {
    let args = if network.security.is_empty() {
        vec![
            "device".into(),
            "wifi".into(),
            "connect".into(),
            network.ssid.clone(),
        ]
    } else {
        let password = password.ok_or("Wi-Fi password is required")?;
        vec![
            "device".into(),
            "wifi".into(),
            "connect".into(),
            network.ssid.clone(),
            "password".into(),
            password.into(),
        ]
    };
    let result = system::run_owned("nmcli", &args, Duration::from_secs(40))?;
    if result.success {
        return Ok(());
    }
    let result = system::run_owned("nmcli", &args, Duration::from_secs(40))?;
    if result.success {
        Ok(())
    } else {
        Err("connect failed — wrong password?".into())
    }
}

pub fn restart_soft(target: &str) -> Result<(), String> {
    match target {
        "bluetooth" => {
            let _ = run("bluetoothctl", &["power", "off"], 10);
            std::thread::sleep(Duration::from_secs(1));
            let on = output("bluetoothctl", &["power", "on"], 10);
            let status = output("bluetoothctl", &["show"], 5);
            if status.contains("Powered: yes") || on.contains("Changing power on succeeded") {
                Ok(())
            } else {
                Err("soft restart failed — try full (sudo)".into())
            }
        }
        "wifi" => {
            let _ = nmcli(&["networking", "off"], 20);
            std::thread::sleep(Duration::from_secs(2));
            let result = nmcli(&["networking", "on"], 30)?;
            if result.success {
                Ok(())
            } else {
                Err("soft restart failed — try full (sudo)".into())
            }
        }
        _ => Err(format!("unknown restart target: {target}")),
    }
}

pub fn restart_service(service: &str, password: &str) -> Result<(), String> {
    if !matches!(service, "bluetooth" | "NetworkManager") {
        return Err("unsupported service restart".into());
    }
    let result = system::run_input(
        "sudo",
        &["-S", "-p", "", "systemctl", "restart", service],
        &format!("{password}\n"),
        Duration::from_secs(60),
    )?;
    if result.success {
        Ok(())
    } else {
        Err(result.stderr.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nmcli_connection_names_with_colons() {
        let values = parse_nm_connections("Home:wireless\nVPN:wireguard\nA:B:wireguard\n");
        assert_eq!(
            values,
            vec![
                ("Home".into(), "wireless".into()),
                ("VPN".into(), "wireguard".into()),
                ("A:B".into(), "wireguard".into()),
            ]
        );
    }

    #[test]
    fn parses_wifi_rows_and_sorts_by_signal() {
        let rows = parse_wifi("*:home:WPA2:75\n:guest::30\n", true);
        assert_eq!(rows[0].ssid, "home");
        assert!(rows[0].in_use);
        assert_eq!(rows[1].signal, 30);
    }

    #[test]
    fn default_weaves_are_named_explicitly() {
        assert_eq!(WEAVES[0].0, "whisper");
        assert_eq!(WEAVES[1].2, "JBL Go 3");
    }

    #[test]
    fn scan_parser_filters_duplicates_and_caps_results() {
        let text = "[NEW] Device 11:22:33:44:55:66 one\n\
[NEW] Device 11:22:33:44:55:66 one\n\
[NEW] Device AA:BB:CC:DD:EE:FF two\n";
        assert_eq!(
            parse_scan_devices(text),
            vec![
                ("11:22:33:44:55:66".into(), "one".into()),
                ("AA:BB:CC:DD:EE:FF".into(), "two".into()),
            ]
        );
    }
}
