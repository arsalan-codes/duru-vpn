//! Passive socket sampling. Only local stream identifiers reach the webview.
use std::net::SocketAddr;

#[cfg(not(target_os = "android"))]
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

#[cfg(not(target_os = "android"))]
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
