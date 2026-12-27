//! Passive socket sampling. Only local stream identifiers reach the webview.
use std::net::SocketAddr;

#[cfg(all(not(target_os = "android"), not(windows)))]
pub fn streams(port: u16) -> Option<Vec<String>> {
    let mut list = Vec::new();
    let mut available = false;
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(raw) = std::fs::read_to_string(table) else {
            continue;
        };
        available = true;
        for line in raw.lines().skip(1) {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 10 || fields[3] != "01" {
                continue;
            }
            if fields[1]
                .rsplit_once(':')
                .and_then(|(_, p)| u16::from_str_radix(p, 16).ok())
                == Some(port)
            {
                list.push(fields[9].to_owned());
            }
        }
    }
    available.then_some(list)
}

#[cfg(target_os = "android")]
pub fn streams(port: u16) -> Option<Vec<String>> {
    use std::os::fd::FromRawFd;
    let mut list = Vec::new();
    for entry in std::fs::read_dir("/proc/self/fd").ok()?.flatten() {
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        if !target.to_string_lossy().starts_with("socket:[") {
            continue;
        }
        let Ok(fd) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        // Duplicate before inspecting so a concurrent close cannot invalidate our handle.
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
        if copy < 0 {
            continue;
        }
        // SAFETY: fcntl returned a new descriptor owned by this scope.
        let socket = unsafe { std::net::TcpStream::from_raw_fd(copy) };
        if socket
            .peer_addr()
            .is_ok_and(|addr| addr.ip().is_loopback() && addr.port() == port)
        {
            list.push(target.to_string_lossy().into_owned());
        }
    }
    Some(list)
}

#[cfg(all(not(target_os = "android"), not(windows)))]
pub fn interfaces() -> Option<serde_json::Value> {
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let primary = routes
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            if fields.next()? != "00000000" {
                return None;
            }
            Some((fields.nth(4)?.parse::<u64>().ok()?, name))
        })
        .min()
        .map(|(_, name)| name);
    let devices = std::fs::read_to_string("/proc/net/dev").ok()?;
    let mut choices = Vec::new();
    for (name, row) in devices.lines().filter_map(|line| line.split_once(':')) {
        let name = name.trim();
        if name == "lo" {
            continue;
        }
        let fields = row
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        if fields.len() < 12 {
            continue;
        }
        let kind = if name.starts_with("wl") {
            "Wi-Fi"
        } else if name.starts_with("en") || name.starts_with("eth") {
            "Ethernet"
        } else {
            name
        };
        choices.push(serde_json::json!({"name":name,"label":kind,"primary":Some(name)==primary,
            "rx":fields[0],"tx":fields[8],"packets":fields[1]+fields[9],"dropped":fields[3]+fields[11]}));
    }
    choices.sort_by_key(|item| item["primary"] != true);
    let mut active = choices.first()?.clone();
    active["interfaces"] = serde_json::Value::Array(choices);
    Some(active)
}

// ---------------------------------------------------------------------------
// Windows: netstat for streams, Get-NetAdapterStatistics for counters.
// Both are spawned at most a few times per second (cached); parsing is pure
// and unit-tested on every platform.
// ---------------------------------------------------------------------------

#[cfg(any(windows, test))]
fn parse_netstat(raw: &str, port: u16) -> Vec<String> {
    let mut list = Vec::new();
    for line in raw.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        // Proto  Local Address  Foreign Address  State  PID
        if fields.len() < 5 || !fields[0].eq_ignore_ascii_case("tcp") {
            continue;
        }
        if !fields[3].eq_ignore_ascii_case("established") {
            continue;
        }
        let local_port = fields[1]
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok());
        if local_port == Some(port) {
            list.push(format!("{}->{}#{}", fields[1], fields[2], fields[4]));
        }
    }
    list
}

#[cfg(any(windows, test))]
fn parse_windows_interfaces(raw: &str) -> Option<serde_json::Value> {
    let root: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let primary = root.get("primary").and_then(|v| v.as_str());
    let stats = root.get("stats")?.as_array()?;
    let number = |item: &serde_json::Value, key: &str| -> u64 {
        item.get(key)
            .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)))
            .unwrap_or(0)
    };
    let mut choices = Vec::new();
    for item in stats {
        let Some(name) = item.get("Name").and_then(|v| v.as_str()) else {
            continue;
        };
        if name.to_ascii_lowercase().contains("loopback") {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let label = if lower.contains("wi-fi") || lower.contains("wireless") || lower.contains("wlan") {
            "Wi-Fi"
        } else if lower.contains("ethernet") {
            "Ethernet"
        } else {
            name
        };
        let packets = number(item, "ReceivedUnicastPackets")
            + number(item, "ReceivedMulticastPackets")
            + number(item, "SentUnicastPackets")
            + number(item, "SentMulticastPackets");
        choices.push(serde_json::json!({
            "name": name,
            "label": label,
            "primary": Some(name) == primary,
            "rx": number(item, "ReceivedBytes"),
            "tx": number(item, "SentBytes"),
            "packets": packets,
            "dropped": number(item, "ReceivedDiscardedPackets") + number(item, "OutboundDiscardedPackets"),
        }));
    }
    if choices.is_empty() {
        return None;
    }
    // Primary first; otherwise keep the adapter with the most traffic first
    // so Usage still works before a default route exists.
    choices.sort_by(|a, b| {
        let primary_rank = |item: &serde_json::Value| item["primary"] != true;
        primary_rank(a).cmp(&primary_rank(b)).then_with(|| {
            let total = |item: &serde_json::Value| {
                item["rx"].as_u64().unwrap_or(0) + item["tx"].as_u64().unwrap_or(0)
            };
            total(b).cmp(&total(a))
        })
    });
    let mut active = choices.first()?.clone();
    active["interfaces"] = serde_json::Value::Array(choices);
    Some(active)
}

#[cfg(windows)]
fn run_hidden(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    // Bounded: a hung netstat/PowerShell must not stall state polling.
    let mut child = std::process::Command::new(program)
        .args(args)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                break child.wait().ok()?;
            }
        }
    };
    let stdout = reader.join().unwrap_or_default();
    status
        .success()
        .then(|| String::from_utf8_lossy(&stdout).into_owned())
}

#[cfg(windows)]
pub fn streams(port: u16) -> Option<Vec<String>> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, u16, Vec<String>)>> = Mutex::new(None);
    if let Ok(cache) = CACHE.lock() {
        if let Some((at, cached_port, list)) = cache.as_ref() {
            if *cached_port == port && at.elapsed() < Duration::from_millis(500) {
                return Some(list.clone());
            }
        }
    }
    let raw = run_hidden("netstat", &["-ano", "-p", "TCP"])?;
    let list = parse_netstat(&raw, port);
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), port, list.clone()));
    }
    Some(list)
}

#[cfg(windows)]
pub fn interfaces() -> Option<serde_json::Value> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, serde_json::Value)>> = Mutex::new(None);
    if let Ok(cache) = CACHE.lock() {
        if let Some((at, value)) = cache.as_ref() {
            if at.elapsed() < Duration::from_millis(700) {
                return Some(value.clone());
            }
        }
    }
    const SCRIPT: &str = "$stats=@(Get-NetAdapterStatistics | Select-Object Name,ReceivedBytes,SentBytes,ReceivedUnicastPackets,ReceivedMulticastPackets,SentUnicastPackets,SentMulticastPackets,ReceivedDiscardedPackets,OutboundDiscardedPackets); $primary=(Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | Sort-Object RouteMetric,InterfaceMetric | Select-Object -First 1).InterfaceAlias; [pscustomobject]@{primary=$primary;stats=$stats} | ConvertTo-Json -Compress -Depth 3";
    let raw = run_hidden(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", SCRIPT],
    )?;
    let value = parse_windows_interfaces(&raw)?;
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), value.clone()));
    }
    Some(value)
}

// DNS echoes from Cloudflare via the configured SOCKS UDP relay. No direct fallback.
pub fn loss(proxy: SocketAddr) -> std::io::Result<Vec<bool>> {
    use std::io::{Error, Read, Write};
    use std::net::{Ipv4Addr, TcpStream, UdpSocket};
    use std::time::{Duration, Instant};
    if proxy.ip() != Ipv4Addr::LOCALHOST {
        return Err(Error::other("A local IPv4 listener is required"));
    }
    let limit = Duration::from_secs(3);
    let mut control = TcpStream::connect_timeout(&proxy, limit)?;
    control.set_read_timeout(Some(limit))?;
    control.set_write_timeout(Some(limit))?;
    control.write_all(&[5, 1, 0])?;
    let mut buf = [0; 1536];
    control.read_exact(&mut buf[..2])?;
    if buf[..2] != [5, 0] {
        return Err(Error::other("SOCKS negotiation failed"));
    }
    control.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])?;
    control.read_exact(&mut buf[..4])?;
    if buf[..4] != [5, 0, 0, 1] {
        return Err(Error::other("This route does not carry UDP"));
    }
    control.read_exact(&mut buf[..6])?;
    if buf[..4] != [127, 0, 0, 1] {
        return Err(Error::other("Expected a loopback relay"));
    }
    let relay = UdpSocket::bind("127.0.0.1:0")?;
    relay.connect((Ipv4Addr::LOCALHOST, u16::from_be_bytes([buf[4], buf[5]])))?;
    let mut query = vec![
        0, 0, 0, 1, 1, 1, 1, 1, 0, 53, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0,
    ];
    query.extend_from_slice(b"\x07example\x03com\x00\x00\x01\x00\x01");
    let mut received = vec![false; 10];
    for id in 0..10 {
        query[11] = id;
        relay.send(&query)?;
        std::thread::sleep(Duration::from_millis(100));
    }
    let deadline = Instant::now() + limit;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        relay.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        match relay.recv(&mut buf) {
            Ok(n) if n >= 22 && buf[..11] == query[..11] && buf[12] & 128 != 0 && buf[11] < 10 => {
                received[buf[11] as usize] = true;
                if received.iter().all(|v| *v) {
                    break;
                }
            }
            Ok(_) => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break
            }
            Err(e) => return Err(e),
        }
    }
    Ok(received)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream, UdpSocket},
    };

    #[test]
    fn counts_open_stream_and_detects_one_lost_probe() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (mut accepted, _) = listener.accept().unwrap();
        client.write_all(&[5]).unwrap();
        accepted.read_exact(&mut [0]).unwrap();
        assert_eq!(streams(addr.port()).unwrap().len(), 1);
        drop(client);
        drop(accepted);
        let fixture = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0; 512];
            conn.read_exact(&mut buf[..3]).unwrap();
            conn.write_all(&[5, 0]).unwrap();
            conn.read_exact(&mut buf[..10]).unwrap();
            assert_eq!(buf[1], 3);
            let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
            relay
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
            reply.extend(relay.local_addr().unwrap().port().to_be_bytes());
            conn.write_all(&reply).unwrap();
            for _ in 0..10 {
                let (n, peer) = relay.recv_from(&mut buf).unwrap();
                if buf[11] != 4 {
                    buf[12] |= 128;
                    relay.send_to(&buf[..n], peer).unwrap();
                }
            }
        });
        let result = loss(addr).unwrap();
        fixture.join().unwrap();
        assert!(!result[4]);
        assert_eq!(result.iter().filter(|ok| **ok).count(), 9);
    }
}

#[cfg(test)]
mod windows_parse_tests {
    use super::*;

    #[test]
    fn netstat_counts_only_established_local_proxy_streams() {
        let raw = "\
Active Connections\n\
  Proto  Local Address          Foreign Address        State           PID\n\
  TCP    127.0.0.1:19050        127.0.0.1:51001        ESTABLISHED     4242\n\
  TCP    127.0.0.1:19050        127.0.0.1:51002        TIME_WAIT       4242\n\
  TCP    [::1]:19050            [::1]:51003            ESTABLISHED     4242\n\
  TCP    192.168.1.5:51004      1.2.3.4:443            ESTABLISHED     99\n\
  UDP    127.0.0.1:19050        *:*                                    4242\n";
        let streams = parse_netstat(raw, 19050);
        assert_eq!(streams.len(), 2);
        assert!(streams[0].contains("51001"));
        assert!(parse_netstat(raw, 9050).is_empty());
    }

    #[test]
    fn adapter_statistics_pick_primary_and_sum_packets() {
        let raw = r#"{"primary":"Wi-Fi","stats":[
          {"Name":"Ethernet","ReceivedBytes":100,"SentBytes":50,"ReceivedUnicastPackets":1,"SentUnicastPackets":2},
          {"Name":"Wi-Fi","ReceivedBytes":1000,"SentBytes":500,"ReceivedUnicastPackets":10,"ReceivedMulticastPackets":3,"SentUnicastPackets":7,"SentMulticastPackets":1,"ReceivedDiscardedPackets":2,"OutboundDiscardedPackets":1},
          {"Name":"Loopback Pseudo-Interface 1","ReceivedBytes":99999,"SentBytes":99999}
        ]}"#;
        let value = parse_windows_interfaces(raw).unwrap();
        assert_eq!(value["name"], "Wi-Fi");
        assert_eq!(value["label"], "Wi-Fi");
        assert_eq!(value["rx"], 1000);
        assert_eq!(value["packets"], 21);
        assert_eq!(value["dropped"], 3);
        assert_eq!(value["interfaces"].as_array().unwrap().len(), 2);
        assert!(parse_windows_interfaces("not json").is_none());
        assert!(parse_windows_interfaces(r#"{"primary":null,"stats":[]}"#).is_none());
    }
}
