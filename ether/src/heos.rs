//! HEOS LAN control and roster cache.
//!
//! The status path is deliberately cache-only. The speakers list may discover
//! devices when `cached` is false; control actions resolve from the roster and
//! may discover when no suitable cached entry is available.

use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEOS_PORT: u16 = 1255;
const HTTP_PORT: u16 = 8099;
const MAX_REPLY: usize = 65_536;

fn home_path(parts: &[&str]) -> PathBuf {
    let mut path = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    for part in parts {
        path.push(part);
    }
    path
}

fn cache_path() -> PathBuf {
    home_path(&[".config", "ether", "heos.json"])
}

fn http_info_path() -> PathBuf {
    home_path(&[".config", "ether", "heos-http.json"])
}

/// Return the cached HEOS roster without performing network discovery.
pub fn cached_roster() -> Vec<Value> {
    read_roster(&cache_path())
}

/// Refresh the roster from HEOS LAN discovery, falling back to the cache.
pub fn refresh_roster() -> Vec<Value> {
    roster(true)
}

fn read_roster(path: &Path) -> Vec<Value> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    value
        .get("players")
        .and_then(Value::as_array)
        .map(|players| {
            players
                .iter()
                .filter(|player| player.is_object())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn write_roster(players: &[Value]) {
    let path = cache_path();
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let _ = fs::write(
        path,
        serde_json::to_vec(&json!({"ts": timestamp, "players": players})).unwrap_or_default(),
    );
}

/// Decode the HEOS stream, which may contain adjacent newline-free JSON values.
fn parse_replies(text: &str) -> Vec<Value> {
    serde_json::Deserializer::from_str(text)
        .into_iter::<Value>()
        .take_while(Result::is_ok)
        .filter_map(Result::ok)
        .filter(Value::is_object)
        .collect()
}

fn rpc(ip: &str, uris: &[String]) -> Vec<Value> {
    rpc_timeout(ip, uris, Duration::from_secs(3))
}

fn rpc_timeout(ip: &str, uris: &[String], timeout: Duration) -> Vec<Value> {
    let address = format!("{ip}:{HEOS_PORT}");
    let Ok(addresses) = address.to_socket_addrs() else {
        return Vec::new();
    };
    let Some(address) = addresses.into_iter().next() else {
        return Vec::new();
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, timeout) else {
        return Vec::new();
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let mut commands = String::new();
    for uri in uris {
        commands.push_str(uri);
        commands.push('\n');
    }
    if stream.write_all(commands.as_bytes()).is_err() {
        return Vec::new();
    }

    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        if bytes.len() >= MAX_REPLY {
            break;
        }
        let read_len = buffer.len().min(MAX_REPLY - bytes.len());
        match stream.read(&mut buffer[..read_len]) {
            Ok(0) => break,
            Ok(count) => {
                bytes.extend_from_slice(&buffer[..count]);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break
            }
            Err(_) => break,
        }
    }
    parse_replies(&String::from_utf8_lossy(&bytes))
}

fn ssdp(timeout: Duration) -> Vec<String> {
    let request = concat!(
        "M-SEARCH * HTTP/1.1\r\n",
        "HOST: 239.255.255.250:1900\r\n",
        "MAN: \"ssdp:discover\"\r\n",
        "MX: 1\r\n",
        "ST: urn:schemas-upnp-org:device:HEOSDevice:1\r\n\r\n"
    );
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = socket.set_multicast_ttl_v4(2);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
    if socket
        .send_to(request.as_bytes(), "239.255.255.250:1900")
        .is_err()
    {
        return Vec::new();
    }

    let until = Instant::now() + timeout;
    let mut found = Vec::new();
    let mut buffer = [0u8; 2048];
    while Instant::now() < until {
        match socket.recv_from(&mut buffer) {
            Ok((count, address)) => {
                if String::from_utf8_lossy(&buffer[..count])
                    .to_ascii_uppercase()
                    .contains("HEOS")
                {
                    let ip = address.ip().to_string();
                    if !found.contains(&ip) {
                        found.push(ip);
                    }
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    found
}

/// UDP connect is used only to ask the kernel which IPv4 route/interface it
/// would select; no datagram payload is sent.
fn local_ipv4() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    let text = ip.to_string();
    (!ip.is_unspecified() && !text.starts_with("127.")).then_some(text)
}

fn tcp_sweep(timeout: Duration) -> Vec<String> {
    let Some(local) = local_ipv4() else {
        return Vec::new();
    };
    let Some((base, _)) = local.rsplit_once('.') else {
        return Vec::new();
    };
    let mut workers = Vec::with_capacity(254);
    for host in 1..=254 {
        let candidate = format!("{base}.{host}");
        if candidate == local {
            continue;
        }
        workers.push(thread::spawn(move || {
            let address = format!("{candidate}:{HEOS_PORT}");
            let socket_address = address.to_socket_addrs().ok()?.next()?;
            TcpStream::connect_timeout(&socket_address, timeout)
                .ok()
                .map(|_| candidate)
        }));
    }
    workers
        .into_iter()
        .filter_map(|worker| worker.join().ok().flatten())
        .collect()
}

fn fleet_from(ip: &str) -> Vec<Value> {
    let replies = rpc(ip, &["heos://player/get_players".to_string()]);
    for reply in replies {
        if reply.pointer("/heos/result").and_then(Value::as_str) == Some("success") {
            if let Some(players) = reply.get("payload").and_then(Value::as_array) {
                return players
                    .iter()
                    .filter(|player| player.is_object())
                    .cloned()
                    .collect();
            }
        }
    }
    Vec::new()
}

fn roster(refresh: bool) -> Vec<Value> {
    if !refresh {
        return cached_roster();
    }
    let mut devices = ssdp(Duration::from_secs(1));
    devices.extend(tcp_sweep(Duration::from_millis(600)));
    for ip in devices {
        let players = fleet_from(&ip);
        if !players.is_empty() {
            write_roster(&players);
            return players;
        }
    }
    cached_roster()
}

fn query_value(message: &str, key: &str) -> Option<String> {
    message.split('&').find_map(|part| {
        let (found, value) = part.split_once('=')?;
        (found == key).then(|| value.to_string())
    })
}

fn enrich(mut players: Vec<Value>) -> Vec<Value> {
    let Some(ip) = players
        .first()
        .and_then(|player| player.get("ip"))
        .and_then(Value::as_str)
        .filter(|ip| !ip.is_empty())
        .map(str::to_string)
    else {
        return players;
    };
    for player in &mut players {
        let Some(pid) = player.get("pid").and_then(Value::as_i64) else {
            continue;
        };
        let replies = rpc(
            &ip,
            &[
                format!("heos://player/get_play_state?pid={pid}"),
                format!("heos://player/get_volume?pid={pid}"),
            ],
        );
        for reply in replies {
            if let Some(payload) = reply.get("payload").and_then(Value::as_object) {
                if let Some(state) = payload.get("state") {
                    player["state"] = state.clone();
                }
                if let Some(level) = payload.get("level") {
                    player["volume"] = level.clone();
                }
            }
            if let Some(message) = reply.pointer("/heos/message").and_then(Value::as_str) {
                if let Some(state) = query_value(message, "state") {
                    player["state"] = Value::String(state);
                }
                if let Some(level) =
                    query_value(message, "level").and_then(|level| level.parse::<i64>().ok())
                {
                    player["volume"] = json!(level);
                }
            }
        }
        if player.get("state").and_then(Value::as_str) == Some("play") {
            for reply in rpc(
                &ip,
                &[format!("heos://player/get_now_playing_info?pid={pid}")],
            ) {
                let Some(payload) = reply.get("payload").and_then(Value::as_object) else {
                    continue;
                };
                let bits: Vec<&str> = ["artist", "song", "station"]
                    .iter()
                    .filter_map(|key| payload.get(*key).and_then(Value::as_str))
                    .filter(|value| !value.is_empty())
                    .take(2)
                    .collect();
                if !bits.is_empty() {
                    player["now"] = Value::String(bits.join(" — "));
                }
            }
        }
    }
    players
}

fn resolve(roster: &[Value], hint: Option<&str>) -> Option<(String, i64, Value)> {
    let valid = |player: &Value| {
        Some((
            player.get("ip")?.as_str()?.to_string(),
            player.get("pid")?.as_i64()?,
            player.clone(),
        ))
    };
    if let Some(hint) = hint.filter(|hint| !hint.is_empty()) {
        let hint = hint.to_lowercase();
        return roster.iter().find_map(|player| {
            let name_matches = player
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase()
                .contains(&hint);
            let pid_matches =
                player.get("pid").map(|pid| pid.to_string()).as_deref() == Some(hint.as_str());
            (name_matches || pid_matches)
                .then(|| valid(player))
                .flatten()
        });
    }
    roster
        .iter()
        .find(|player| {
            player
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase()
                .contains("vanguarda")
        })
        .or_else(|| roster.first())
        .and_then(valid)
}

fn ok(replies: &[Value]) -> bool {
    replies
        .iter()
        .any(|reply| reply.pointer("/heos/result").and_then(Value::as_str) == Some("success"))
}

fn control(ip: &str, uri: String) -> bool {
    ok(&rpc(ip, &[uri]))
}

fn set_play_state(pid: i64, ip: &str, state: &str) -> bool {
    control(
        ip,
        format!("heos://player/set_play_state?pid={pid}&state={state}"),
    )
}

fn set_volume(pid: i64, ip: &str, level: i64) -> bool {
    control(
        ip,
        format!(
            "heos://player/set_volume?pid={pid}&level={}",
            level.clamp(0, 100)
        ),
    )
}

fn set_mute(pid: i64, ip: &str, muted: bool) -> bool {
    control(
        ip,
        format!(
            "heos://player/set_mute?pid={pid}&state={}",
            if muted { "on" } else { "off" }
        ),
    )
}

fn play_url(pid: i64, ip: &str, url: &str) -> bool {
    control(
        ip,
        format!(
            "heos://browse/play_stream?pid={pid}&url={}",
            percent_encode(url)
        ),
    )
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn find_dlna_sid(ip: &str) -> Option<i64> {
    for reply in rpc(ip, &["heos://browse/get_music_sources".to_string()]) {
        if let Some(sources) = reply.get("payload").and_then(Value::as_array) {
            for source in sources {
                if source.get("type").and_then(Value::as_str) == Some("heos_server")
                    && source
                        .get("name")
                        .map(Value::to_string)
                        .unwrap_or_default()
                        .to_uppercase()
                        .contains("VANGUARDA")
                {
                    if let Some(sid) = source.get("sid").and_then(value_i64) {
                        return Some(sid);
                    }
                }
            }
        }
    }
    for reply in rpc(ip, &["heos://browse/browse?sid=1024".to_string()]) {
        if let Some(items) = reply.get("payload").and_then(Value::as_array) {
            for item in items {
                if item
                    .get("name")
                    .map(Value::to_string)
                    .unwrap_or_default()
                    .to_uppercase()
                    .contains("VANGUARDA")
                {
                    if let Some(sid) = item.get("sid").and_then(value_i64) {
                        return Some(sid);
                    }
                }
            }
        }
    }
    None
}

fn value_i64(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn dlna_find(ip: &str, sid: i64, query: &str) -> Option<(String, String)> {
    for container in ["1$4", "1$14", "64", "1", "64$0"] {
        for reply in rpc(
            ip,
            &[format!("heos://browse/browse?sid={sid}&cid={container}")],
        ) {
            let Some(items) = reply.get("payload").and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                if !name.contains(&query.to_lowercase())
                    && !name
                        .replace(' ', "")
                        .contains(&query.to_lowercase().replace(' ', ""))
                {
                    continue;
                }
                if let (Some(cid), Some(mid)) = (item.get("cid"), item.get("mid")) {
                    return Some((
                        cid.to_string().trim_matches('"').to_string(),
                        mid.to_string().trim_matches('"').to_string(),
                    ));
                }
                if item.get("playable").and_then(Value::as_str) == Some("yes") {
                    if let Some(mid) = item.get("mid") {
                        return Some((
                            container.to_string(),
                            mid.to_string().trim_matches('"').to_string(),
                        ));
                    }
                }
            }
        }
    }
    None
}

fn dlna_cast(ip: &str, pid: i64, source: &Path) -> Result<(), String> {
    let source = source
        .canonicalize()
        .map_err(|error| format!("cannot resolve cast file: {error}"))?;
    let music = home_path(&["Music"]);
    let in_dlna = [PathBuf::from("/tmp/dlna"), music]
        .iter()
        .filter_map(|directory| directory.canonicalize().ok())
        .any(|directory| source.starts_with(directory));
    let target = if in_dlna {
        source.clone()
    } else {
        let directory = PathBuf::from("/tmp/dlna");
        fs::create_dir_all(&directory)
            .map_err(|error| format!("create DLNA directory: {error}"))?;
        let target = directory.join(
            source
                .file_name()
                .ok_or_else(|| "cast path has no filename".to_string())?,
        );
        let needs_copy = fs::metadata(&target)
            .map(|target_metadata| {
                fs::metadata(&source)
                    .map(|source_metadata| target_metadata.len() != source_metadata.len())
                    .unwrap_or(true)
            })
            .unwrap_or(true);
        if needs_copy {
            fs::copy(&source, &target).map_err(|error| format!("copy to DLNA failed: {error}"))?;
        }
        target
    };

    let mut sid = find_dlna_sid(ip);
    if sid.is_none() {
        thread::sleep(Duration::from_secs(2));
        sid = find_dlna_sid(ip);
    }
    let sid = sid.ok_or_else(|| {
        "DLNA server VANGUARDA-DLNA not found — is minidlna running on 192.168.8.186:8200?"
            .to_string()
    })?;
    let stem = target
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let full_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let query = if stem.chars().count() >= 4 {
        stem.to_string()
    } else {
        full_name.to_string()
    };
    for candidate in [
        stem.to_string(),
        full_name.to_string(),
        query.chars().take(12).collect(),
    ] {
        if let Some((cid, mid)) = dlna_find(ip, sid, &candidate) {
            if control(
                ip,
                format!("heos://browse/add_to_queue?pid={pid}&sid={sid}&cid={cid}&mid={mid}&aid=1"),
            ) {
                return Ok(());
            }
        }
    }
    Err(format!(
        "track not found in DLNA for query '{query}' (sid {sid})"
    ))
}

fn serve_file(path: &Path) -> Result<(String, u16, u32), String> {
    let absolute = path
        .canonicalize()
        .map_err(|error| format!("cannot resolve cast file: {error}"))?;
    let directory = absolute
        .parent()
        .ok_or_else(|| "cast file has no parent directory".to_string())?;
    let directory_text = directory.to_string_lossy().to_string();
    let filename = absolute
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "cast filename is not valid UTF-8".to_string())?;
    let lan = local_ipv4().ok_or_else(|| "no LAN IP — not on 192.168.8.x?".to_string())?;

    let mut port = None;
    for candidate in HTTP_PORT..HTTP_PORT + 20 {
        if let Ok(listener) = std::net::TcpListener::bind(("0.0.0.0", candidate)) {
            drop(listener);
            port = Some(candidate);
            break;
        }
    }
    let port = port.ok_or_else(|| "no free HEOS HTTP cast port (8099–8118)".to_string())?;

    let info_path = http_info_path();
    let previous = fs::read(&info_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_else(|| json!({}));
    if previous.get("port").and_then(value_i64) != Some(i64::from(port))
        || previous.get("dir").and_then(Value::as_str) != Some(directory_text.as_str())
    {
        if let Some(pid) = previous
            .get("pid")
            .and_then(value_i64)
            .filter(|pid| *pid > 1)
        {
            stop_previous_http_server(pid as u32, previous.get("dir").and_then(Value::as_str));
        }
    }

    let log_path = home_path(&[".cache", "ether-heos-http.log"]);
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create HTTP log directory: {error}"))?;
    }
    let log = File::options()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| format!("open HTTP cast log: {error}"))?;
    let child = Command::new("python3")
        .args([
            "-m",
            "http.server",
            &port.to_string(),
            "--bind",
            "0.0.0.0",
            "--directory",
            &directory_text,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("start HTTP cast server: {error}"))?;
    let pid = child.id();
    if let Some(parent) = info_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create HEOS config directory: {error}"))?;
    }
    fs::write(
        &info_path,
        serde_json::to_vec(&json!({
            "port": port,
            "dir": directory_text,
            "pid": pid,
            "lan": lan
        }))
        .map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("write HTTP cast info: {error}"))?;
    thread::sleep(Duration::from_millis(600));
    Ok((
        format!("http://{lan}:{port}/{}", percent_encode(filename)),
        port,
        pid,
    ))
}

fn stop_previous_http_server(pid: u32, expected_directory: Option<&str>) {
    let command_line = fs::read(format!("/proc/{pid}/cmdline"))
        .map(|bytes| String::from_utf8_lossy(&bytes).replace('\0', " "))
        .unwrap_or_default();
    let is_expected_server = command_line.contains("python")
        && command_line.contains("http.server")
        && expected_directory
            .map(|directory| command_line.contains(directory))
            .unwrap_or(false);
    if is_expected_server {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
    }
}

fn upnp_cast(ip: &str, url: &str) -> bool {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:SetAVTransportURI xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\"><InstanceID>0</InstanceID><CurrentURI>{url}</CurrentURI><CurrentURIMetaData></CurrentURIMetaData></u:SetAVTransportURI></s:Body></s:Envelope>"
    );
    if !upnp_request(ip, "SetAVTransportURI", &body) {
        return false;
    }
    let play = "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:Play xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\"><InstanceID>0</InstanceID><Speed>1</Speed></u:Play></s:Body></s:Envelope>";
    upnp_request(ip, "Play", play)
}

fn upnp_request(ip: &str, action: &str, body: &str) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(
        &std::net::SocketAddr::new(
            ip.parse()
                .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)),
            60006,
        ),
        Duration::from_secs(4),
    ) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let request = format!(
        "POST /upnp/control/renderer_dvc/AVTransport HTTP/1.0\r\nHost: {ip}:60006\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"urn:schemas-upnp-org:service:AVTransport:1#{action}\"\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut response = Vec::new();
    let mut buffer = [0; 4096];
    while response.len() < 4096 {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => response.extend_from_slice(&buffer[..count]),
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&response).contains("200 OK")
}

fn print_roster(players: &[Value]) {
    println!();
    if players.is_empty() {
        println!("  no HEOS speakers found — SSDP + tcp/1255 sweep came up empty");
    }
    for player in players {
        let name = display_field(player, "name", "?");
        let model = display_field(player, "model", "?");
        let ip = display_field(player, "ip", "?");
        let network = display_field(player, "network", "");
        let state = player
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_uppercase();
        let volume = player
            .get("volume")
            .filter(|value| !value.is_null())
            .map(|value| format!(" {}%", value))
            .unwrap_or_default();
        let playing = player.get("state").and_then(Value::as_str) == Some("play");
        let now = player
            .get("now")
            .and_then(Value::as_str)
            .map(|now| format!("  —  {now}"))
            .unwrap_or_default();
        println!(
            "  {}  {}  {}  {}  {}  ·  {}{}{}",
            if playing { "▶" } else { "·" },
            name,
            model,
            ip,
            network,
            state,
            volume,
            now
        );
    }
    println!();
}

fn display_field(player: &Value, key: &str, fallback: &str) -> String {
    player
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_string()
}

fn print_result(success: bool, action: &str, speaker: &str) {
    let message = format!("{action} {speaker}");
    println!(
        "  {} {}",
        if success { "✓" } else { "✗" },
        message.trim_end()
    );
}

/// Run a HEOS speaker action. `status` is cache-only; `list`/`speakers`
/// discovery is enabled unless `cached` is true.
pub fn run_speakers(
    action: &str,
    value: Option<&str>,
    speaker: Option<&str>,
    cached: bool,
) -> Result<i32, String> {
    let action = action.to_lowercase();
    let value = value.map(str::trim).filter(|value| !value.is_empty());
    if matches!(
        action.as_str(),
        "list" | "ls" | "status" | "show" | "speakers"
    ) {
        let refresh = !cached && action != "status";
        let players = roster(refresh);
        let players = if players.is_empty() {
            players
        } else if action == "status" {
            players
        } else {
            enrich(players)
        };
        print_roster(&players);
        return Ok(0);
    }

    let mut players = cached_roster();
    let mut target = resolve(&players, speaker);
    if target.is_none() && !cached {
        players = roster(true);
        target = resolve(&players, speaker);
        if target.is_none() {
            // A second refresh with a name hint matches the legacy resolver.
            players = roster(true);
            target = resolve(&players, speaker);
        }
    }
    let Some((ip, pid, info)) = target else {
        eprintln!("no HEOS speaker found — try: ether speakers");
        return Ok(1);
    };
    let name = display_field(&info, "name", "?");

    match action.as_str() {
        "pause" | "resume" | "play" | "stop" if action != "play" || value.is_none() => {
            let (label, state) = match action.as_str() {
                "pause" => ("pause", "pause"),
                "stop" => ("stop", "stop"),
                _ => ("resume", "play"),
            };
            let success = set_play_state(pid, &ip, state);
            print_result(success, label, &name);
            Ok(i32::from(!success))
        }
        "next" | "skip" => {
            let success = control(&ip, format!("heos://player/play_next?pid={pid}"));
            print_result(success, "next", &name);
            Ok(i32::from(!success))
        }
        "prev" | "previous" => {
            let success = control(&ip, format!("heos://player/play_previous?pid={pid}"));
            print_result(success, "prev", &name);
            Ok(i32::from(!success))
        }
        "vol" | "volume" => {
            let Some(value) = value else {
                let replies = rpc(&ip, &[format!("heos://player/get_volume?pid={pid}")]);
                let mut level = None;
                for reply in replies {
                    if let Some(payload_level) = reply.pointer("/payload/level") {
                        level = Some(payload_level.to_string());
                    }
                    if let Some(message) = reply.pointer("/heos/message").and_then(Value::as_str) {
                        if let Some(parsed) = query_value(message, "level") {
                            level = Some(parsed);
                        }
                    }
                }
                println!(
                    "  {name} volume: {}",
                    level.unwrap_or_else(|| "?".to_string())
                );
                return Ok(0);
            };
            let Ok(level) = value.trim_end_matches('%').trim().parse::<i64>() else {
                eprintln!("volume must be 0-100");
                return Ok(1);
            };
            let success = set_volume(pid, &ip, level);
            print_result(success, &format!("{name} volume → {level}%"), "");
            Ok(i32::from(!success))
        }
        "mute" => {
            let mut mode = value.unwrap_or("toggle").to_lowercase();
            if mode == "toggle" {
                let replies = rpc(&ip, &[format!("heos://player/get_mute?pid={pid}")]);
                let muted = replies.iter().any(|reply| {
                    reply
                        .pointer("/heos/message")
                        .and_then(Value::as_str)
                        .map(|message| message.contains("state=on"))
                        .unwrap_or(false)
                        || reply.pointer("/payload/state").and_then(Value::as_str) == Some("on")
                });
                mode = if muted { "off" } else { "on" }.to_string();
            }
            let muted = matches!(mode.as_str(), "on" | "1" | "true" | "mute");
            let success = set_mute(pid, &ip, muted);
            print_result(success, &format!("{name} mute → {mode}"), "");
            Ok(i32::from(!success))
        }
        "play"
            if value
                .map(|value| value.starts_with("http"))
                .unwrap_or(false) =>
        {
            let url = value.unwrap_or_default();
            let success = play_url(pid, &ip, url);
            print_result(success, &format!("play url → {name}"), "");
            Ok(i32::from(!success))
        }
        "cast" => {
            let Some(value) = value else {
                eprintln!("usage: ether speakers cast <file> [--speaker NAME]");
                return Ok(1);
            };
            let path = find_cast_file(value);
            let Some(path) = path else {
                eprintln!("file not found: {value}");
                return Ok(1);
            };
            match dlna_cast(&ip, pid, &path) {
                Ok(()) => {
                    println!(
                        "  ✓ cast {} → {name} (DLNA)",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    );
                    Ok(0)
                }
                Err(dlna_error) => match serve_file(&path) {
                    Ok((url, port, server_pid)) => {
                        let mut success = play_url(pid, &ip, &url);
                        if !success && name.contains("Cave") {
                            success = upnp_cast(&ip, &url);
                        }
                        println!(
                            "  {} cast {} → {} (HTTP fallback)",
                            if success { "✓" } else { "✗" },
                            path.file_name().unwrap_or_default().to_string_lossy(),
                            name
                        );
                        println!("    url: {url}  (port {port}, pid {server_pid})");
                        if success {
                            Ok(0)
                        } else {
                            eprintln!("  DLNA failed: {dlna_error}");
                            eprintln!("  cast failed — is minidlna on 192.168.8.186:8200 running?");
                            Ok(1)
                        }
                    }
                    Err(fallback_error) => {
                        eprintln!("cast failed: {dlna_error} / fallback: {fallback_error}");
                        Ok(1)
                    }
                },
            }
        }
        _ => {
            eprintln!("unknown speakers action: {action} — try: list, pause, resume, stop, next, prev, vol <n>, mute [on|off], cast <file>, play <url>");
            Ok(1)
        }
    }
}

fn find_cast_file(value: &str) -> Option<PathBuf> {
    let direct = if value.starts_with("~/") {
        home_path(&[&value[2..]])
    } else {
        PathBuf::from(value)
    };
    if direct.exists() {
        return Some(direct);
    }
    let music = home_path(&["Music"]);
    fn find(root: &Path, prefix: &str) -> Option<PathBuf> {
        let entries = fs::read_dir(root).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = find(&path, prefix) {
                    return Some(found);
                }
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.starts_with(prefix))
                .unwrap_or(false)
            {
                return Some(path);
            }
        }
        None
    }
    find(&music, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adjacent_json_replies_and_keeps_objects_only() {
        let replies =
            parse_replies(r#"{"heos":{"result":"success"}}{"payload":[1,2]}[1,2] trailing"#);
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["heos"]["result"], "success");
        assert_eq!(replies[1]["payload"][1], 2);
    }

    #[test]
    fn query_parameter_parser_handles_ampersands_and_missing_keys() {
        assert_eq!(
            query_value("state=play&level=34&source=aux", "level"),
            Some("34".to_string())
        );
        assert_eq!(query_value("state=play", "volume"), None);
    }

    #[test]
    fn default_target_prefers_vanguarda_then_first_roster_entry() {
        let players = vec![
            json!({"name":"Kitchen","ip":"192.0.2.2","pid":2}),
            json!({"name":"Vanguarda Office","ip":"192.0.2.3","pid":3}),
        ];
        let resolved = resolve(&players, None).unwrap();
        assert_eq!(resolved.1, 3);
        assert_eq!(resolve(&players[..1], None).unwrap().1, 2);
    }

    #[test]
    fn target_hint_matches_name_or_pid_case_insensitively() {
        let players = vec![json!({"name":"Vanguarda Office","ip":"192.0.2.3","pid":123})];
        assert_eq!(resolve(&players, Some("OFFICE")).unwrap().1, 123);
        assert_eq!(resolve(&players, Some("123")).unwrap().1, 123);
        assert!(resolve(&players, Some("missing")).is_none());
    }

    #[test]
    fn url_encoding_escapes_all_non_unreserved_bytes() {
        assert_eq!(
            percent_encode("http://x/a b?c=é"),
            "http%3A%2F%2Fx%2Fa%20b%3Fc%3D%C3%A9"
        );
    }

    #[test]
    fn empty_or_malformed_cache_is_a_pure_empty_roster() {
        let path = PathBuf::from("/path-that-does-not-exist/ether-heos-test.json");
        assert!(read_roster(&path).is_empty());
        assert_eq!(
            read_roster_from_bytes(br#"{"players":[{"name":"A"},4]}"#),
            1
        );
    }

    fn read_roster_from_bytes(bytes: &[u8]) -> usize {
        serde_json::from_slice::<Value>(bytes)
            .ok()
            .and_then(|value| value.get("players").and_then(Value::as_array).cloned())
            .map(|players| players.iter().filter(|player| player.is_object()).count())
            .unwrap_or_default()
    }
}
