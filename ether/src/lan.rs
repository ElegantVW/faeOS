//! Static wired IPv4 profiles managed by Ether for systemd-networkd.
//!
//! The parsing and rendering helpers are side-effect free. The apply/remove
//! functions are privileged host operations and are kept separate so callers
//! (including a future TUI) can obtain explicit user confirmation first.

use crate::system;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const PROFILE_PREFIX: &str = "10-ether-";
const PROFILE_MARKER: &str = "# managed-by: ether link";
const NETWORK_DIR: &str = "/etc/systemd/network";
const SUDO_TIMEOUT: Duration = Duration::from_secs(90);
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Validate a static IPv4 address in CIDR form and return its canonical form.
pub fn parse_cidr(text: &str) -> Result<String, String> {
    let raw = text.trim();
    if raw.is_empty() {
        return Err("address required — e.g. 192.168.11.1/24".into());
    }
    let Some((address, prefix)) = raw.split_once('/') else {
        return Err("CIDR form required — e.g. 192.168.11.1/24".into());
    };
    if prefix.contains('/') {
        return Err(format!("not an address/prefix: invalid prefix `{prefix}`"));
    }
    let ip = address
        .parse::<IpAddr>()
        .map_err(|error| format!("not an address/prefix: {error}"))?;
    let IpAddr::V4(address) = ip else {
        return Err("IPv4 only — IPv6 is not woven yet".into());
    };
    let prefix = prefix
        .parse::<u8>()
        .ok()
        .filter(|prefix| *prefix <= 32)
        .ok_or_else(|| format!("not an address/prefix: invalid prefix `{prefix}`"))?;
    Ok(format!("{address}/{prefix}"))
}

/// Parse an optional gateway. CIDR gateways retain the legacy network-address
/// normalization; a blank value means no gateway.
pub fn parse_gateway(text: &str) -> Result<Option<String>, String> {
    let raw = text.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let Some((address, mask)) = raw.split_once('/') else {
        let parsed = raw
            .parse::<IpAddr>()
            .map_err(|error| format!("not a gateway: {error}"))?;
        return match parsed {
            IpAddr::V4(address) => Ok(Some(address.to_string())),
            IpAddr::V6(_) => Err("gateway must be IPv4".into()),
        };
    };
    if mask.contains('/') {
        return Err("not a gateway: invalid prefix".into());
    }
    let address = address
        .parse::<IpAddr>()
        .map_err(|error| format!("not a gateway: {error}"))?;
    let IpAddr::V4(address) = address else {
        return Err("gateway must be IPv4".into());
    };
    let prefix = gateway_prefix(mask).ok_or_else(|| "not a gateway: invalid prefix".to_owned())?;
    Ok(Some(network_address(address, prefix).to_string()))
}

/// Parse optional comma- or whitespace-separated IPv4 DNS servers.
pub fn parse_dns(text: &str) -> Result<Vec<String>, String> {
    let mut servers = Vec::new();
    for part in text
        .split(|character: char| character == ',' || character.is_whitespace())
        .filter(|part| !part.is_empty())
    {
        let address = part
            .parse::<IpAddr>()
            .map_err(|_| format!("not a DNS address: {part}"))?;
        match address {
            IpAddr::V4(address) => servers.push(address.to_string()),
            IpAddr::V6(_) => return Err(format!("DNS must be IPv4: {part}")),
        }
    }
    Ok(servers)
}

/// Build the systemd-networkd filename for an Ether-woven profile.
pub fn profile_filename(dev: &str) -> String {
    let safe: String = dev
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || "._-".contains(character) {
                character
            } else {
                '_'
            }
        })
        .collect();
    let safe = if safe.is_empty() { "lan" } else { &safe };
    format!("{PROFILE_PREFIX}{safe}.network")
}

/// Render a validated static IPv4 profile as a `.network` file.
pub fn profile_content(dev: &str, address: &str, gateway: Option<&str>, dns: &[String]) -> String {
    let mut lines = vec![
        PROFILE_MARKER.to_owned(),
        "[Match]".to_owned(),
        format!("Name={dev}"),
        String::new(),
        "[Network]".to_owned(),
        format!("Address={address}"),
    ];
    if let Some(gateway) = gateway.filter(|gateway| !gateway.is_empty()) {
        lines.push(format!("Gateway={gateway}"));
    }
    lines.extend(
        dns.iter()
            .filter(|server| !server.is_empty())
            .map(|server| format!("DNS={server}")),
    );
    lines.join("\n") + "\n"
}

/// Return `.network` files Ether manages, by filename prefix or marker.
///
/// As in the original Ether interface, an unreadable network directory is
/// reported as an empty list and unreadable individual files are skipped.
pub fn managed_profiles() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(NETWORK_DIR) else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("network") {
            continue;
        }
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PROFILE_PREFIX))
        {
            profiles.push(path);
            continue;
        }
        if fs::read_to_string(&path).is_ok_and(|contents| contents.contains(PROFILE_MARKER)) {
            profiles.push(path);
        }
    }
    profiles.sort();
    profiles
}

/// Apply a static profile, then reload and reconfigure systemd-networkd.
///
/// `gateway` and `dns` use the same blank/optional and comma-or-space-separated
/// conventions as the pure parsing helpers. The password is sent only to
/// `sudo -S` on the child process's stdin.
pub fn apply_profile(
    dev: &str,
    cidr: &str,
    gateway: &str,
    dns: &str,
    password: &str,
) -> Result<String, String> {
    if dev.trim().is_empty() || dev.chars().any(char::is_control) {
        return Err("interface name is required and must not contain control characters".into());
    }
    let address = parse_cidr(cidr)?;
    let gateway = parse_gateway(gateway)?;
    let dns = parse_dns(dns)?;
    let name = profile_filename(dev);
    let destination = Path::new(NETWORK_DIR).join(&name);
    let content = profile_content(dev, &address, gateway.as_deref(), &dns);
    let staged = StagedProfile::create(&content)?;
    let destination = destination.to_string_lossy().into_owned();
    let interface = dev.to_owned();

    for args in [
        vec![
            "install".to_owned(),
            "-m".to_owned(),
            "644".to_owned(),
            staged.path.to_string_lossy().into_owned(),
            destination,
        ],
        vec!["networkctl".to_owned(), "reload".to_owned()],
        vec!["networkctl".to_owned(), "reconfigure".to_owned(), interface],
    ] {
        sudo_run(&args, password)?;
    }
    Ok(format!("wired profile woven into {dev}"))
}

/// Remove a currently managed profile after explicit caller confirmation,
/// then reload networkd. A false `confirmed` value performs no host operation.
pub fn remove_profile(path: &Path, password: &str, confirmed: bool) -> Result<String, String> {
    if !confirmed {
        return Err("profile removal was not confirmed".into());
    }
    if !managed_profiles().iter().any(|managed| managed == path) {
        return Err("profile is not an Ether-managed networkd profile".into());
    }
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "invalid profile path".to_owned())?;
    sudo_run(
        &[
            "rm".into(),
            "-f".into(),
            path.to_string_lossy().into_owned(),
        ],
        password,
    )?;
    sudo_run(&["networkctl".into(), "reload".into()], password)?;
    Ok(format!("unravelled {filename}"))
}

fn gateway_prefix(mask: &str) -> Option<u8> {
    if let Ok(prefix) = mask.parse::<u8>() {
        return (prefix <= 32).then_some(prefix);
    }
    let mask = mask.parse::<Ipv4Addr>().ok()?.to_bits();
    // ipaddress accepts either a dotted netmask or (when it starts with zero)
    // a dotted hostmask.
    let netmask = if mask >> 24 == 0 { !mask } else { mask };
    let prefix = netmask.leading_ones() as u8;
    let expected = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    (netmask == expected).then_some(prefix)
}

fn network_address(address: Ipv4Addr, prefix: u8) -> Ipv4Addr {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    Ipv4Addr::from(u32::from(address) & mask)
}

fn sudo_run(args: &[String], password: &str) -> Result<(), String> {
    let mut argv = vec!["-S", "-p", ""];
    argv.extend(args.iter().map(String::as_str));
    let input = format!("{password}\n");
    let result = system::run_input("sudo", &argv, &input, SUDO_TIMEOUT)
        .map_err(|error| format!("sudo failed: {error}"))?;
    if result.success {
        return Ok(());
    }
    let message = if result.stderr.trim().is_empty() {
        &result.stdout
    } else {
        &result.stderr
    };
    let tail = message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .last()
        .unwrap_or("sudo failed");
    Err(tail.to_owned())
}

struct StagedProfile {
    path: PathBuf,
}

impl StagedProfile {
    fn create(contents: &str) -> Result<Self, String> {
        let directory = std::env::temp_dir();
        for _ in 0..100 {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = directory.join(format!("ether-{}-{sequence}.network", std::process::id()));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(contents.as_bytes()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(format!("could not stage the profile: {error}"));
                    }
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("could not stage the profile: {error}")),
            }
        }
        Err("could not stage the profile: temporary filename collisions".into())
    }
}

impl Drop for StagedProfile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_cidr_and_rejects_non_ipv4_or_missing_prefix() {
        assert_eq!(parse_cidr(" 192.168.11.7/24 ").unwrap(), "192.168.11.7/24");
        assert!(parse_cidr("192.168.11.7").is_err());
        assert!(parse_cidr("192.168.11.7/33").is_err());
        assert!(parse_cidr("2001:db8::1/64").is_err());
    }

    #[test]
    fn parses_optional_gateway_and_dns() {
        assert_eq!(parse_gateway("  ").unwrap(), None);
        assert_eq!(
            parse_gateway("192.168.11.1").unwrap().as_deref(),
            Some("192.168.11.1")
        );
        assert_eq!(
            parse_gateway("192.168.11.29/24").unwrap().as_deref(),
            Some("192.168.11.0")
        );
        assert!(parse_gateway("2001:db8::1").is_err());
        assert_eq!(
            parse_dns("1.1.1.1, 8.8.8.8\n9.9.9.9").unwrap(),
            ["1.1.1.1", "8.8.8.8", "9.9.9.9"]
        );
        assert!(parse_dns("2001:db8::1").is_err());
    }

    #[test]
    fn renders_profile_with_optional_routes_and_dns() {
        assert_eq!(
            profile_content(
                "enp2s0",
                "192.168.11.7/24",
                Some("192.168.11.1"),
                &["1.1.1.1".into(), "8.8.8.8".into()],
            ),
            concat!(
                "# managed-by: ether link\n",
                "[Match]\n",
                "Name=enp2s0\n",
                "\n",
                "[Network]\n",
                "Address=192.168.11.7/24\n",
                "Gateway=192.168.11.1\n",
                "DNS=1.1.1.1\n",
                "DNS=8.8.8.8\n",
            )
        );
        assert_eq!(
            profile_content("enp2s0", "192.168.11.7/24", None, &[]),
            concat!(
                "# managed-by: ether link\n",
                "[Match]\n",
                "Name=enp2s0\n",
                "\n",
                "[Network]\n",
                "Address=192.168.11.7/24\n",
            )
        );
    }

    #[test]
    fn sanitizes_profile_filename_and_uses_fallback() {
        assert_eq!(
            profile_filename(" enp2s0/side "),
            "10-ether-enp2s0_side.network"
        );
        assert_eq!(profile_filename(" / "), "10-ether-_.network");
        assert_eq!(profile_filename("  "), "10-ether-lan.network");
    }
}
