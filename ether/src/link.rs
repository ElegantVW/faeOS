use crate::{system, ui};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::time::Duration;

const PREF_METRIC: u32 = 50;
const BACK_METRIC: u32 = 100;

#[derive(Clone, Debug)]
pub struct LinkPath {
    pub dev: String,
    pub kind: String,
    pub label: String,
    pub driver: String,
    pub speed: Option<i64>,
    pub operstate: String,
    pub carrier: bool,
    pub ips: Vec<String>,
    pub gateway: String,
    pub metric: Option<u32>,
    pub connection: String,
    pub nm_type: String,
    pub nm_state: String,
    pub networkd: Value,
    pub current: bool,
    pub usable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Discovery {
    pub default: Option<Route>,
    pub paths: Vec<LinkPath>,
    pub networkmanager: bool,
    pub networkd: bool,
    pub selection: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub via: String,
    pub dev: String,
    pub metric: u32,
    pub raw: String,
}

fn ip(args: &[&str]) -> String {
    system::run("ip", args, Duration::from_secs(8))
        .map(|output| output.stdout)
        .unwrap_or_default()
}

fn default_routes(text: &str) -> Vec<Route> {
    let mut routes = Vec::new();
    for line in text.lines() {
        let parts: Vec<_> = line.split_whitespace().collect();
        let mut route = Route {
            raw: line.trim().to_string(),
            ..Route::default()
        };
        for pair in parts.windows(2) {
            match pair[0] {
                "via" => route.via = pair[1].to_string(),
                "dev" => route.dev = pair[1].to_string(),
                "metric" => route.metric = pair[1].parse().unwrap_or(0),
                _ => {}
            }
        }
        if !route.dev.is_empty() {
            routes.push(route);
        }
    }
    routes.sort_by_key(|route| route.metric);
    routes
}

fn iface_ips(text: &str) -> std::collections::HashMap<String, Vec<String>> {
    let mut output = std::collections::HashMap::new();
    let mut dev = String::new();
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) && !line.trim().is_empty() {
            dev = line
                .split_once(':')
                .map(|(_, rest)| {
                    rest.trim_start()
                        .split(':')
                        .next()
                        .unwrap_or("")
                        .to_string()
                })
                .unwrap_or_default();
        } else if line.contains("inet ") && !dev.is_empty() {
            let mut fields = line.split_whitespace();
            while let Some(field) = fields.next() {
                if field == "inet" {
                    if let Some(address) = fields.next() {
                        output
                            .entry(dev.clone())
                            .or_insert_with(Vec::new)
                            .push(address.to_string());
                    }
                    break;
                }
            }
        }
    }
    output
}

fn classify(dev: &str, devlink: &str, uevent: &str, wireless: bool) -> &'static str {
    if dev == "lo" {
        "loopback"
    } else if devlink.contains("/usb") {
        "usb"
    } else if wireless || uevent.contains("DEVTYPE=wlan") {
        "wifi"
    } else if devlink.starts_with("/sys/devices/virtual") {
        let name = dev.to_ascii_lowercase();
        if name.contains("vpn") || name.contains("tailscale") {
            "vpn"
        } else {
            "other"
        }
    } else {
        "lan"
    }
}

fn label(kind: &str, dev: &str) -> &'static str {
    match kind {
        "lan" => "wired LAN",
        "usb" => "USB tether",
        "wifi" => "wifi",
        "vpn" => "VPN",
        _ if dev.to_ascii_lowercase().contains("tailscale") => "tailscale",
        _ => "other path",
    }
}

fn networkctl_status(dev: &str) -> Value {
    let Ok(result) = system::run("networkctl", &["status", dev], Duration::from_secs(8)) else {
        return json!({});
    };
    if !result.success && result.stdout.trim().is_empty() {
        return json!({});
    }
    let mut state = String::new();
    let mut gateway = String::new();
    let mut dns = Vec::new();
    let mut addresses = Vec::new();
    let mut network_file = String::new();
    for line in result.stdout.lines() {
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.split_whitespace().next().unwrap_or("");
        match key.trim().to_ascii_lowercase().as_str() {
            "state" => {
                state = line
                    .split_once(':')
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap_or_default()
            }
            "address" if !value.is_empty() => addresses.push(value.to_string()),
            "gateway" if !value.is_empty() => gateway = value.to_string(),
            "dns" if !value.is_empty() => dns.push(value.to_string()),
            "network file" if !value.is_empty() => {
                network_file = line
                    .split_once(':')
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap_or_default()
            }
            _ => {}
        }
    }
    json!({"state": state, "gateway": gateway, "dns": dns, "addresses": addresses, "network_file": network_file})
}

pub fn discover() -> Discovery {
    let routes = default_routes(&ip(&["route", "show", "default"]));
    let route_ips = iface_ips(&ip(&["-4", "addr", "show"]));
    let sysfs = Path::new("/sys/class/net");
    let mut output = Discovery {
        default: routes.first().cloned(),
        networkmanager: system::which("nmcli").is_some(),
        networkd: system::which("networkctl").is_some(),
        ..Discovery::default()
    };
    output.selection = load_selection();
    let devs = match fs::read_dir(sysfs) {
        Ok(entries) => entries.filter_map(Result::ok).collect::<Vec<_>>(),
        Err(_) => return output,
    };
    for entry in devs {
        let dev = entry.file_name().to_string_lossy().to_string();
        let base = entry.path();
        let uevent = fs::read_to_string(base.join("uevent")).unwrap_or_default();
        let devlink = fs::canonicalize(base.join("device"))
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let wireless = base.join("wireless").is_dir();
        let kind = classify(&dev, &devlink, &uevent, wireless);
        if kind == "loopback" {
            continue;
        }
        let driver = fs::read_link(base.join("device/driver"))
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        let read = |name: &str| {
            fs::read_to_string(base.join(name))
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let speed = read("speed").parse::<i64>().ok().filter(|speed| *speed > 0);
        let operstate = read("operstate");
        let carrier = read("carrier") == "1";
        let networkd = if output.networkd {
            networkctl_status(&dev)
        } else {
            json!({})
        };
        let route = routes.iter().find(|route| route.dev == dev);
        let gateway = route
            .map(|route| route.via.clone())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                networkd
                    .get("gateway")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let connection = networkd
            .get("network_file")
            .and_then(Value::as_str)
            .map(|file| file.rsplit('/').next().unwrap_or(file).to_string())
            .filter(|file| !file.is_empty())
            .or_else(|| {
                networkd
                    .get("state")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let ips = route_ips.get(&dev).cloned().unwrap_or_default();
        let is_current = output
            .default
            .as_ref()
            .is_some_and(|route| route.dev == dev);
        output.paths.push(LinkPath {
            dev: dev.clone(),
            kind: kind.into(),
            label: label(kind, &dev).into(),
            driver,
            speed,
            operstate: operstate.clone(),
            carrier,
            ips: ips.clone(),
            gateway,
            metric: route.map(|route| route.metric),
            connection,
            nm_type: if networkd
                .as_object()
                .is_some_and(|object| !object.is_empty())
            {
                "networkd"
            } else {
                ""
            }
            .into(),
            nm_state: networkd
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
            networkd,
            current: is_current,
            usable: (carrier || operstate == "up") && !ips.is_empty(),
        });
    }
    output.paths.sort_by(|a, b| a.dev.cmp(&b.dev));
    output
}

fn load_selection() -> Value {
    let path = system::home_path(&[".config", "ether", "link.json"]);
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn save_selection(selection: &Value) -> Result<(), String> {
    let path = system::home_path(&[".config", "ether", "link.json"]);
    let parent = path.parent().ok_or("link config has no parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temp = parent.join(format!(".link.json.{}.tmp", std::process::id()));
    fs::write(
        &temp,
        serde_json::to_vec(selection).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    fs::rename(&temp, path).map_err(|error| error.to_string())
}

fn to_json(discovery: &Discovery) -> Value {
    let paths = discovery.paths.iter().map(|path| json!({
        "dev": path.dev, "kind": path.kind, "label": path.label,
        "driver": path.driver, "speed": path.speed, "operstate": path.operstate,
        "carrier": path.carrier, "ips": path.ips, "gateway": path.gateway,
        "metric": path.metric, "connection": path.connection, "nm_type": path.nm_type,
        "nm_state": path.nm_state, "networkd": path.networkd, "current": path.current, "usable": path.usable,
    })).collect::<Vec<_>>();
    json!({
        "default": discovery.default.as_ref().map(|route| json!({
            "via": route.via, "dev": route.dev, "metric": route.metric, "raw": route.raw
        })),
        "paths": paths,
        "networkmanager": discovery.networkmanager,
        "networkd": discovery.networkd,
        "selection": discovery.selection,
    })
}

fn selection_commands(
    candidate: &LinkPath,
    discovery: &Discovery,
) -> Result<Vec<Vec<String>>, String> {
    let mut commands = Vec::new();
    let current = discovery.default.as_ref();
    let current_path =
        current.and_then(|route| discovery.paths.iter().find(|path| path.dev == route.dev));
    let managed = |path: &LinkPath| {
        matches!(path.kind.as_str(), "lan" | "usb" | "wifi")
            && !path.dev.to_ascii_lowercase().contains("tailscale")
    };
    if let Some(current_path) = current_path {
        if current_path.dev != candidate.dev
            && managed(current_path)
            && !current_path.gateway.is_empty()
            && current_path.gateway != candidate.gateway
        {
            commands.push(vec![
                "ip".into(),
                "route".into(),
                "replace".into(),
                "default".into(),
                "via".into(),
                current_path.gateway.clone(),
                "dev".into(),
                current_path.dev.clone(),
                "metric".into(),
                BACK_METRIC.to_string(),
            ]);
        }
    }
    if !candidate.gateway.is_empty() {
        commands.push(vec![
            "ip".into(),
            "route".into(),
            "replace".into(),
            "default".into(),
            "via".into(),
            candidate.gateway.clone(),
            "dev".into(),
            candidate.dev.clone(),
            "metric".into(),
            PREF_METRIC.to_string(),
        ]);
    } else if candidate.kind == "lan" {
        commands.push(vec![
            "networkctl".into(),
            "reconfigure".into(),
            candidate.dev.clone(),
        ]);
    } else {
        return Err(format!(
            "no gateway on {} ({}) — is it connected?",
            candidate.label, candidate.dev
        ));
    }
    Ok(commands)
}

fn run_route_command(command: &[String]) -> Result<(), String> {
    let Some((program, args)) = command.split_first() else {
        return Err("empty route command".into());
    };
    let output = system::run_owned(program, args, Duration::from_secs(90))?;
    if output.success {
        return Ok(());
    }
    let error = output
        .stderr
        .lines()
        .last()
        .or_else(|| output.stdout.lines().last())
        .unwrap_or("command failed");
    let denied = [
        "permission",
        "permitted",
        "denied",
        "authorized",
        "allowed",
        "commit",
    ]
    .iter()
    .any(|needle| error.to_ascii_lowercase().contains(needle));
    if !denied {
        return Err(error.to_string());
    }
    let mut elevated = vec!["-n".to_string(), program.clone()];
    elevated.extend(args.iter().cloned());
    let output = system::run_owned("sudo", &elevated, Duration::from_secs(90))?;
    if output.success {
        return Ok(());
    }
    Err("needs sudo — run the corresponding command with sudo".into())
}

pub fn run_link(
    target: Option<&str>,
    json_output: bool,
    dry_run: bool,
    quiet: bool,
) -> Result<i32, String> {
    let discovery = discover();
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&to_json(&discovery)).map_err(|error| error.to_string())?
        );
        return Ok(0);
    }
    let target = target.unwrap_or("").trim().to_ascii_lowercase();
    if target.is_empty() {
        if quiet {
            return Ok(0);
        }
        show_discovery(&discovery);
        return Ok(0);
    }
    let wanted = match target.as_str() {
        "lan" | "wired" | "ethernet" => "lan",
        "usb" | "tether" | "tethering" => "usb",
        "wifi" | "wireless" => "wifi",
        other => other,
    };
    let candidate = discovery
        .paths
        .iter()
        .find(|path| path.kind == wanted && path.usable)
        .or_else(|| discovery.paths.iter().find(|path| path.kind == wanted))
        .or_else(|| {
            discovery.paths.iter().find(|path| {
                path.connection.to_ascii_lowercase().contains(wanted)
                    || path.dev.to_ascii_lowercase() == wanted
            })
        });
    let Some(candidate) = candidate else {
        if !quiet {
            println!(
                "{}",
                ui::box_text(
                    &[
                        format!("no such path — {target}"),
                        format!(
                            "candidates: {}",
                            discovery
                                .paths
                                .iter()
                                .map(|path| path.kind.as_str())
                                .collect::<std::collections::BTreeSet<_>>()
                                .into_iter()
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    ],
                    "Ether",
                    None,
                    ui::term_width(),
                )
            );
        }
        return Ok(1);
    };
    let selection = json!({
        "preferred": if candidate.connection.is_empty() { candidate.kind.clone() } else { candidate.connection.clone() },
        "dev": candidate.dev,
        "ts": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
    });
    if candidate.current && !dry_run {
        save_selection(&selection)?;
        if !quiet {
            println!(
                "{}",
                ui::box_text(
                    &[format!(
                        "{} ({}) already carries the default route",
                        candidate.label, candidate.dev
                    )],
                    "Ether",
                    None,
                    ui::term_width()
                )
            );
        }
        return Ok(0);
    }
    let commands = match selection_commands(candidate, &discovery) {
        Ok(commands) => commands,
        Err(error) => {
            if !quiet {
                println!(
                    "{}",
                    ui::box_text(&[error], "Ether", None, ui::term_width())
                );
            }
            return Ok(1);
        }
    };
    if dry_run {
        if !quiet {
            let mut lines = vec![format!(
                "dry run — would steer to {} ({})",
                candidate.label, candidate.dev
            )];
            lines.extend(
                commands
                    .iter()
                    .map(|command| format!("  $ {}", command.join(" "))),
            );
            println!("{}", ui::box_text(&lines, "Ether", None, ui::term_width()));
        }
        return Ok(0);
    }
    for command in commands {
        if let Err(error) = run_route_command(&command) {
            if !quiet {
                println!(
                    "{}",
                    ui::box_text(
                        &[format!("could not steer to {}: {error}", candidate.label)],
                        "Ether",
                        None,
                        ui::term_width()
                    )
                );
            }
            return Ok(1);
        }
    }
    save_selection(&selection)?;
    if !quiet {
        println!(
            "{}",
            ui::box_text(
                &[format!(
                    "the ether bends to {} ({})",
                    candidate.label, candidate.dev
                )],
                "Ether",
                None,
                ui::term_width()
            )
        );
    }
    Ok(0)
}

fn show_discovery(discovery: &Discovery) {
    let mut lines = Vec::new();
    if let Some(route) = &discovery.default {
        let current = discovery.paths.iter().find(|path| path.dev == route.dev);
        lines.push(format!(
            "▶ current: {} · {} · {} via {} · metric {}",
            current
                .map(|path| path.label.as_str())
                .unwrap_or("unmanaged"),
            route.dev,
            current
                .and_then(|path| path.ips.first())
                .map(String::as_str)
                .unwrap_or("—"),
            route.via,
            route.metric,
        ));
    } else {
        lines.push("▶ current: no default route — offline?".into());
    }
    if let Some(preferred) = discovery.selection.get("preferred").and_then(Value::as_str) {
        lines.push(format!("· selected: {preferred}"));
    }
    lines.push("candidates:".into());
    for path in &discovery.paths {
        lines.push(format!(
            "  {} {:<12} {:<16} {:<18} {}",
            if path.current { "▶" } else { "·" },
            path.label,
            path.dev,
            path.ips.first().map(String::as_str).unwrap_or("—"),
            if path.usable { "usable" } else { "down" },
        ));
    }
    lines.push("select: ether link lan | usb | tether | wifi | <connection>".into());
    println!("{}", ui::box_text(&lines, "link", None, ui::term_width()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_sorts_default_routes() {
        let routes = default_routes(
            "default via 10.0.0.1 dev enp1s0 metric 100\n\
default via 192.168.1.1 dev wlp2s0 metric 50\n",
        );
        assert_eq!(routes[0].dev, "wlp2s0");
        assert_eq!(routes[0].via, "192.168.1.1");
    }

    #[test]
    fn maps_ipv4_addresses_to_interface() {
        let ips = iface_ips(
            "2: enp1s0: <UP>\n    inet 192.168.1.10/24 scope global enp1s0\n\
3: wlp2s0: <UP>\n    inet 192.168.1.12/24 scope global wlp2s0\n",
        );
        assert_eq!(ips["enp1s0"], vec!["192.168.1.10/24"]);
        assert_eq!(ips["wlp2s0"], vec!["192.168.1.12/24"]);
    }

    #[test]
    fn classifies_interfaces_without_touching_host() {
        assert_eq!(classify("enp1s0", "/sys/devices/pci/foo", "", false), "lan");
        assert_eq!(
            classify("enx1", "/sys/devices/pci/usb1/foo", "", false),
            "usb"
        );
        assert_eq!(classify("wlan0", "", "DEVTYPE=wlan", false), "wifi");
        assert_eq!(
            classify("tailscale0", "/sys/devices/virtual/net", "", false),
            "vpn"
        );
    }

    #[test]
    fn route_selection_does_not_touch_virtual_or_vpn_path() {
        let discovery = Discovery {
            default: Some(Route {
                dev: "tailscale0".into(),
                via: "100.64.0.1".into(),
                ..Route::default()
            }),
            paths: vec![LinkPath {
                dev: "tailscale0".into(),
                kind: "vpn".into(),
                label: "VPN".into(),
                gateway: "100.64.0.1".into(),
                ..empty_path()
            }],
            ..Discovery::default()
        };
        let candidate = LinkPath {
            dev: "enp1s0".into(),
            kind: "lan".into(),
            label: "wired LAN".into(),
            gateway: "192.168.1.1".into(),
            ..empty_path()
        };
        let commands = selection_commands(&candidate, &discovery).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0][0], "ip");
        assert_eq!(commands[0][9], "50");
    }

    fn empty_path() -> LinkPath {
        LinkPath {
            dev: String::new(),
            kind: String::new(),
            label: String::new(),
            driver: String::new(),
            speed: None,
            operstate: String::new(),
            carrier: false,
            ips: Vec::new(),
            gateway: String::new(),
            metric: None,
            connection: String::new(),
            nm_type: String::new(),
            nm_state: String::new(),
            networkd: Value::Null,
            current: false,
            usable: false,
        }
    }
}
