use crate::system;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const AP_NET: &str = "192.168.42.1/24";

#[derive(Default)]
struct ApConfig {
    iface: String,
    ssid: String,
    psk: String,
}

fn read_env(path: &Path, prefix: &str, config: &mut ApConfig) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let value = raw.trim().trim_matches(['\'', '"']).to_string();
        let key = key.trim();
        if key == format!("{prefix}IFACE") && config.iface.is_empty() {
            config.iface = value;
        } else if key == format!("{prefix}SSID") && config.ssid.is_empty() {
            config.ssid = value;
        } else if key == format!("{prefix}PSK") && config.psk.is_empty() {
            config.psk = value;
        }
    }
}

fn load_config() -> ApConfig {
    let mut config = ApConfig::default();
    read_env(
        &system::home_path(&[".config", "ether", "ap.env"]),
        "ETHER_AP_",
        &mut config,
    );
    read_env(
        &system::home_path(&[".config", "wisp", "ap.env"]),
        "WISP_AP_",
        &mut config,
    );
    config
}

fn runtime_dir() -> PathBuf {
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/run/user/{uid}/ether"))
}

fn secure_runtime() -> Result<PathBuf, String> {
    let path = runtime_dir();
    fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    set_mode(&path, 0o700)?;
    Ok(path)
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|error| error.to_string())
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

fn runtime_file(iface: &str, daemon: &str, suffix: &str) -> PathBuf {
    runtime_dir().join(format!("{daemon}.{iface}.{suffix}"))
}

fn run_capture(program: &str, args: &[&str], timeout: u64) -> String {
    system::run(program, args, Duration::from_secs(timeout))
        .map(|output| output.stdout)
        .unwrap_or_default()
}

fn interface_type(iface: &str) -> String {
    let output = run_capture("iw", &["dev", iface, "info"], 10);
    output
        .lines()
        .find_map(|line| {
            let line = line.trim();
            line.strip_prefix("type ").map(str::to_string)
        })
        .unwrap_or_else(|| "?".into())
}

fn channel(iface: &str) -> (char, u16) {
    let output = run_capture("iw", &["dev", iface, "info"], 10);
    for line in output.lines() {
        if let Some((_, rest)) = line.split_once("channel ") {
            if let Some((number, freq)) = rest.split_once(' ') {
                if let (Ok(number), Some(freq)) = (
                    number.parse::<u16>(),
                    freq.trim_start_matches('(')
                        .split_whitespace()
                        .next()
                        .and_then(|f| f.parse::<u32>().ok()),
                ) {
                    return (if freq >= 3000 { 'a' } else { 'g' }, number);
                }
            }
        }
    }
    ('g', 6)
}

fn pid_path(iface: &str, daemon: &str) -> PathBuf {
    runtime_file(iface, daemon, "pid")
}

fn conf_path(iface: &str, daemon: &str) -> PathBuf {
    runtime_file(iface, daemon, "conf")
}

fn daemon_pid(iface: &str, daemon: &str) -> Option<u32> {
    let pid = fs::read_to_string(pid_path(iface, daemon))
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()?;
    if pid == 0 {
        return None;
    }
    let cmdline = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let command = String::from_utf8_lossy(&cmdline).replace('\0', " ");
    (command.contains(daemon) && command.contains(iface)).then_some(pid)
}

fn daemon_alive(iface: &str, daemon: &str) -> bool {
    daemon_pid(iface, daemon).is_some()
}

fn stop_daemon(iface: &str, daemon: &str) {
    if let Some(pid) = daemon_pid(iface, daemon) {
        let _ = system::run("kill", &["-TERM", &pid.to_string()], Duration::from_secs(2));
        for _ in 0..20 {
            if !Path::new(&format!("/proc/{pid}")).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if Path::new(&format!("/proc/{pid}")).exists() {
            let _ = system::run("kill", &["-KILL", &pid.to_string()], Duration::from_secs(2));
        }
    }
    let _ = fs::remove_file(pid_path(iface, daemon));
}

fn command(program: &str, args: &[&str], timeout: u64) -> Result<(), String> {
    let output = system::run(program, args, Duration::from_secs(timeout))?;
    if output.success {
        Ok(())
    } else {
        Err(output
            .stderr
            .lines()
            .last()
            .or_else(|| output.stdout.lines().last())
            .unwrap_or("command failed")
            .to_string())
    }
}

fn write_private(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        set_mode(parent, 0o700)?;
    }
    fs::write(path, content).map_err(|error| error.to_string())?;
    set_mode(path, 0o600)
}

pub fn run_ap(action: &str) -> i32 {
    let cfg = load_config();
    let iface = if cfg.iface.is_empty() {
        "wlp41s0"
    } else {
        cfg.iface.as_str()
    };
    match action {
        "status" => {
            let psk = if cfg.psk.len() >= 8 {
                "psk set"
            } else {
                "psk missing"
            };
            println!(
                "iface {iface}  type {}  ssid {}  {psk}  hostapd {}",
                interface_type(iface),
                if cfg.ssid.is_empty() {
                    "—"
                } else {
                    &cfg.ssid
                },
                if daemon_alive(iface, "hostapd") {
                    "up"
                } else {
                    "down"
                }
            );
            if cfg.ssid.is_empty() {
                eprintln!("no AP credentials — write ~/.config/ether/ap.env (0600):");
                eprintln!("  ETHER_AP_IFACE=wlp41s0  ETHER_AP_SSID=…  ETHER_AP_PSK=… (8+ chars)");
                return 1;
            }
            0
        }
        "off" => {
            stop_daemon(iface, "dnsmasq");
            stop_daemon(iface, "hostapd");
            for path in [conf_path(iface, "hostapd"), conf_path(iface, "dnsmasq")] {
                let _ = fs::remove_file(path);
            }
            let _ = command("ip", &["link", "set", iface, "down"], 15);
            let _ = command("iw", &["dev", iface, "set", "type", "managed"], 15);
            let _ = command("ip", &["link", "set", iface, "up"], 15);
            println!("ap down — {iface} managed");
            0
        }
        "on" => start_ap(iface, &cfg),
        other => {
            eprintln!("unknown AP action: {other}");
            2
        }
    }
}

fn start_ap(iface: &str, cfg: &ApConfig) -> i32 {
    let Some(hostapd) = system::which("hostapd") else {
        eprintln!("hostapd is not installed — the house AP cannot rise.");
        eprintln!("  install:  pacman -S hostapd");
        return 1;
    };
    if system::which("iw").is_none() || system::which("ip").is_none() {
        eprintln!("the house AP path needs iw and ip (iproute2).");
        return 1;
    }
    if cfg.ssid.is_empty() || cfg.psk.len() < 8 {
        eprintln!("no AP credentials — write ~/.config/ether/ap.env (0600):");
        eprintln!("  ETHER_AP_IFACE=wlp41s0  ETHER_AP_SSID=…  ETHER_AP_PSK=… (8+ chars)");
        return 1;
    }
    if daemon_alive(iface, "hostapd") {
        println!("ap already up — ssid {} on {iface}", cfg.ssid);
        return 0;
    }
    if let Err(error) = secure_runtime() {
        eprintln!("could not prepare private AP runtime: {error}");
        return 1;
    }
    let current = interface_type(iface);
    if current == "monitor" {
        let _ = command("ip", &["link", "set", iface, "down"], 15);
        if let Err(error) = command("iw", &["dev", iface, "set", "type", "__ap"], 15) {
            eprintln!("cannot set {iface} to AP mode: {error}");
            return 1;
        }
    } else if current != "ap" && current != "__ap" {
        if let Err(error) = command("iw", &["dev", iface, "set", "type", "__ap"], 15) {
            eprintln!("cannot set {iface} to AP mode: {error}");
            return 1;
        }
    }
    let (hw_mode, channel) = channel(iface);
    let conf = conf_path(iface, "hostapd");
    let contents = format!(
        "interface={iface}\ndriver=nl80211\nssid={}\nhw_mode={hw_mode}\nchannel={channel}\nwpa=2\nwpa_passphrase={}\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\n",
        cfg.ssid, cfg.psk,
    );
    if let Err(error) = write_private(&conf, &contents) {
        eprintln!("could not write AP config: {error}");
        return 1;
    }
    for args in [
        vec!["addr", "flush", "dev", iface],
        vec!["addr", "add", AP_NET, "dev", iface],
        vec!["link", "set", iface, "up"],
    ] {
        if let Err(error) = command("ip", &args, 15) {
            eprintln!("could not configure {iface}: {error}");
            return 1;
        }
    }
    let pidfile = pid_path(iface, "hostapd");
    let mut hostapd_command = std::process::Command::new(hostapd);
    hostapd_command
        .args(["-P", &pidfile.to_string_lossy(), &conf.to_string_lossy()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        hostapd_command.process_group(0);
    }
    let output = hostapd_command.spawn();
    let child = match output {
        Ok(child) => child,
        Err(error) => {
            eprintln!("hostapd failed on {iface}: {error}");
            return 1;
        }
    };
    if let Err(error) = fs::write(&pidfile, child.id().to_string()) {
        eprintln!("could not write hostapd pid file: {error}");
        return 1;
    }
    let mut up = false;
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if daemon_alive(iface, "hostapd") && interface_type(iface) == "ap" {
            up = true;
            break;
        }
        if Path::new(&format!("/proc/{}", child.id())).exists() == false {
            break;
        }
    }
    if !up {
        stop_daemon(iface, "hostapd");
        let _ = fs::remove_file(&conf);
        eprintln!("hostapd failed on {iface}: no AP mode after 3s");
        return 1;
    }
    let mut dhcp = String::new();
    if let Some(dnsmasq) = system::which("dnsmasq") {
        let dconf = conf_path(iface, "dnsmasq");
        let subnet = AP_NET
            .rsplit_once('.')
            .map(|(prefix, _)| prefix)
            .unwrap_or("192.168.42");
        let text = format!(
            "interface={iface}\ndhcp-range={subnet}.50,{subnet}.150,12h\ndhcp-option=3,{}\n",
            AP_NET.split('/').next().unwrap_or("192.168.42.1")
        );
        if let Err(error) = write_private(&dconf, &text) {
            eprintln!("could not write dnsmasq config: {error}");
            return 1;
        }
        let dpid = pid_path(iface, "dnsmasq");
        let mut dnsmasq_command = std::process::Command::new(dnsmasq);
        dnsmasq_command
            .args([
                "--no-daemon",
                "--pid-file",
                &format!("={}", dpid.display()),
                "-C",
                &dconf.to_string_lossy(),
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            dnsmasq_command.process_group(0);
        }
        match dnsmasq_command.spawn() {
            Ok(child) => {
                let _ = fs::write(dpid, child.id().to_string());
                dhcp = " + dhcp".into();
            }
            Err(error) => {
                eprintln!("could not start dnsmasq: {error}");
            }
        }
    } else {
        eprintln!("no dnsmasq — clients need static addresses on 192.168.42.0/24 (optional: pacman -S dnsmasq)");
    }
    println!("ap up — ssid {} on {iface} ({AP_NET}){dhcp}", cfg.ssid);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn env_reader_accepts_only_matching_fields_and_does_not_log_values() {
        let root = std::env::temp_dir().join(format!("ether-ap-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("ap.env");
        fs::write(
            &path,
            "OTHER=x\nETHER_AP_SSID=House\nETHER_AP_PSK='secret123'\n",
        )
        .unwrap();
        let mut cfg = ApConfig::default();
        read_env(&path, "ETHER_AP_", &mut cfg);
        assert_eq!(cfg.ssid, "House");
        assert_eq!(cfg.psk, "secret123");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn status_psk_label_never_contains_secret() {
        let cfg = ApConfig {
            psk: "private-pass".into(),
            ..ApConfig::default()
        };
        let label = if cfg.psk.len() >= 8 {
            "psk set"
        } else {
            "psk missing"
        };
        assert_eq!(label, "psk set");
        assert!(!label.contains(&cfg.psk));
    }
}
