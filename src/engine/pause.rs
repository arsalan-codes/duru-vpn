//! Desktop Pause: direct internet with a warm engine, controlled by a
//! flag file.
//!
//! The desktop UI pauses by creating `pause.flag` next to the status file
//! (see [`crate::config::Config::pause_file_path`]) and resumes by removing
//! it. This is the user's explicit choice: Pause means the system goes
//! direct and unprotected while the engine stays warm, and Resume
//! reconnects fast. It is deliberately *not* fail-closed.
//!
//! A watcher polls the file and publishes the state process-wide. Every
//! SOCKS entry point we own switches on it:
//!
//! * the built-in Tor SOCKS server ([`super::socks`]),
//! * the managed front relay in front of every sidecar engine
//!   ([`super::psiphon::supervise`], Aether), which binds the public SOCKS
//!   port while the sidecar itself listens on a private loopback port,
//! * the Auto winner relay ([`super::smart`]) and Pair & Share
//!   ([`super::share`]).
//!
//! While paused those entry points relay directly instead of through the
//! engine, so proxy-configured programs go direct too. Established
//! sessions are cut on every Pause/Resume transition so applications
//! rebuild them on the newly selected path instead of silently keeping
//! the old one.
//!
//! System-tunnel (TUN) traffic is handled separately: the TUN front-end
//! is stopped while paused and restarted on Resume (see
//! [`super::tun::PausableTun`]), so the whole system routes direct.
//! Health monitors skip their checks while paused so a direct (or
//! refused) probe is never recorded as an engine failure.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing::info;

static PAUSED: AtomicBool = AtomicBool::new(false);
static STATE: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);

/// How often the watcher polls the pause flag file.
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Upper bound on concurrent front-relay sessions.
const MAX_FRONT_SESSIONS: usize = 1024;
/// Bound on a direct SOCKS handshake so a stalled client cannot hold a
/// session slot forever.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Bound on resolving and dialling a direct destination.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether desktop Pause is currently engaged.
pub fn is_paused() -> bool {
    PAUSED.load(Ordering::Acquire)
}

/// Subscribe to pause transitions (used to cut established sessions and
/// to stop/restart the TUN front-end).
pub fn receiver() -> watch::Receiver<bool> {
    STATE.subscribe()
}

fn set_paused(paused: bool) {
    if PAUSED.swap(paused, Ordering::AcqRel) != paused {
        STATE.send_replace(paused);
        if paused {
            info!("desktop Pause engaged: traffic goes direct and unprotected, engine stays warm");
        } else {
            info!("desktop Pause released: traffic goes through the VPN again");
        }
    }
}

/// The flag file is the whole protocol: present means paused. Anything
/// that exists at the path engages Pause; only a missing path means
/// resumed.
pub fn paused_from_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Owns the flag-file watcher. Dropping it stops polling and releases
/// Pause so a later engine run in the same process starts unpaused
/// unless the flag file is still present (the next watcher re-reads it
/// synchronously before the engine accepts traffic).
pub struct PauseGuard {
    task: tokio::task::JoinHandle<()>,
}

impl Drop for PauseGuard {
    fn drop(&mut self) {
        self.task.abort();
        set_paused(false);
    }
}

/// Start watching `path`. The initial state is read synchronously so an
/// engine started while the flag file exists is paused from the first
/// accepted connection, with no race window.
pub fn watch(path: PathBuf) -> PauseGuard {
    set_paused(paused_from_file(&path));
    let task = tokio::spawn(async move {
        loop {
            tokio::time::sleep(POLL_INTERVAL).await;
            set_paused(paused_from_file(&path));
        }
    });
    PauseGuard { task }
}

/// Reserve a private loopback address for a sidecar's own SOCKS listener.
/// The public port is bound by [`serve_front`] instead, which is what
/// lets Pause switch sidecar traffic between the engine and direct.
pub fn internal_addr(public: SocketAddr) -> Result<SocketAddr> {
    let ip = if public.ip().is_loopback() {
        public.ip()
    } else {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    };
    for _ in 0..8 {
        let listener = std::net::TcpListener::bind(SocketAddr::new(ip, 0))
            .context("failed to reserve a private SOCKS port for the engine")?;
        let addr = listener.local_addr()?;
        if addr.port() != public.port() {
            return Ok(addr);
        }
    }
    bail!("could not reserve a private SOCKS port for the engine")
}

/// Resolve once the pause state differs from `initial`. Established
/// sessions select on this so both Pause and Resume cut them and the
/// application rebuilds the connection on the new path.
pub async fn wait_transition(mut state: watch::Receiver<bool>, initial: bool) {
    loop {
        if *state.borrow_and_update() != initial {
            return;
        }
        if state.changed().await.is_err() {
            // The publisher is gone (process teardown); treat it as a
            // transition so sessions do not outlive the engine.
            return;
        }
    }
}

/// Managed SOCKS front relay: accepts on the public listener and, while
/// resumed, forwards the raw stream to the engine's private SOCKS port
/// (the engine speaks the SOCKS handshake itself, so authentication and
/// UDP ASSOCIATE pass through unchanged). While paused it speaks SOCKS5
/// itself and relays directly: TCP CONNECT and UDP ASSOCIATE both go
/// direct, so proxy-configured programs are unprotected exactly like
/// the rest of the system during Pause. Sessions are cut on every
/// transition.
pub async fn serve_front(
    listener: TcpListener,
    target: SocketAddr,
    state: watch::Receiver<bool>,
) -> Result<()> {
    serve_front_ref(&listener, target, state).await
}

/// Borrowed-listener form for callers whose listener outlives one relay
/// session (the Auto winner relay survives route re-selection).
pub async fn serve_front_ref(
    listener: &TcpListener,
    target: SocketAddr,
    state: watch::Receiver<bool>,
) -> Result<()> {
    // Keep the sender alive for the whole relay: this legacy form pins one
    // target, while `serve_front_watch` lets the supervisor swap targets.
    let (_target_tx, target_rx) = watch::channel(target);
    serve_front_inner(listener, target_rx, state).await
}

/// Managed front relay whose upstream target can be swapped while the
/// public listener stays bound. When the target changes, established
/// non-paused sessions are cut so clients re-connect to the new core
/// (make-before-break failover), and new sessions use the latest target.
pub async fn serve_front_watch(
    listener: TcpListener,
    target: watch::Receiver<SocketAddr>,
    state: watch::Receiver<bool>,
) -> Result<()> {
    serve_front_inner(&listener, target, state).await
}

async fn serve_front_inner(
    listener: &TcpListener,
    mut target: watch::Receiver<SocketAddr>,
    state: watch::Receiver<bool>,
) -> Result<()> {
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (client, _peer) = accepted.context("failed to accept a SOCKS connection")?;
                while sessions.try_join_next().is_some() {}
                if sessions.len() >= MAX_FRONT_SESSIONS {
                    drop(client);
                    continue;
                }
                let paused = *state.borrow();
                let state = state.clone();
                let target_addr = *target.borrow_and_update();
                let target_rx = target.clone();
                sessions.spawn(async move {
                    relay_session(client, target_addr, target_rx, state, paused).await;
                });
            }
            Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
        }
    }
}

/// Resolve once `target` differs from the address the session started
/// with. The sender disappearing (teardown) also resolves so sessions do
/// not outlive their relay.
async fn wait_target_change(target: &mut watch::Receiver<SocketAddr>, initial: SocketAddr) {
    loop {
        if *target.borrow_and_update() != initial {
            return;
        }
        if target.changed().await.is_err() {
            return;
        }
    }
}

async fn relay_session(
    mut client: TcpStream,
    target: SocketAddr,
    mut target_rx: watch::Receiver<SocketAddr>,
    state: watch::Receiver<bool>,
    paused: bool,
) {
    let _ = client.set_nodelay(true);
    if paused {
        // The sidecar engines behind the front relay take no SOCKS
        // credentials, so the direct relay mirrors that surface: no-auth
        // only, never an accept-anything password check. Target changes
        // are irrelevant while direct (and Pause ignores them).
        tokio::select! {
            _ = direct_socks_session(&mut client, None) => {}
            _ = wait_transition(state, true) => {}
        }
        return;
    }
    let mut server = match TcpStream::connect(target).await {
        Ok(server) => server,
        Err(_) => return,
    };
    let _ = server.set_nodelay(true);
    tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
        _ = wait_transition(state, false) => {}
        _ = wait_target_change(&mut target_rx, target) => {}
    }
}

/// Speak SOCKS5 on `client` and relay directly, bypassing the engine.
/// `credentials`, when set, are required exactly as the engine would
/// require them; Pause must not widen the authentication surface.
pub(super) async fn direct_socks_session(
    client: &mut TcpStream,
    credentials: Option<(&str, &str)>,
) -> Result<()> {
    let request = tokio::time::timeout(HANDSHAKE_TIMEOUT, negotiate(client, credentials))
        .await
        .context("direct SOCKS handshake timed out")??;
    match request.command {
        0x01 => direct_relay(client, &request.host, request.port, |_| true).await,
        0x03 => udp_associate(client, |_| true).await,
        _ => {
            let _ = send_reply(client, 0x07, None).await;
            bail!("unsupported SOCKS command {}", request.command);
        }
    }
}

/// Connect directly to `host:port`, answer the SOCKS request, and relay
/// until either side closes. Used after a caller (Tor SOCKS) has already
/// negotiated authentication itself.
pub(super) async fn direct_relay(
    client: &mut TcpStream,
    host: &str,
    port: u16,
    allow: impl Fn(IpAddr) -> bool + Send + Sync,
) -> Result<()> {
    match connect_direct(host, port, &allow).await {
        Ok(mut upstream) => {
            let bound = upstream.local_addr().ok();
            send_reply(client, 0x00, bound).await?;
            let _ = upstream.set_nodelay(true);
            tokio::io::copy_bidirectional_with_sizes(client, &mut upstream, 64 * 1024, 64 * 1024)
                .await
                .context("direct relay failed")?;
            Ok(())
        }
        Err(err) => {
            let code = if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused)
            {
                0x05
            } else {
                0x01
            };
            let _ = send_reply(client, code, None).await;
            Err(err)
        }
    }
}

/// Resolve `host` and dial it directly, trying each allowed address.
/// `allow` filters resolved addresses (Pair & Share passes its
/// public-only policy so a direct session cannot reach the LAN through
/// a hostname that resolves privately).
pub(super) async fn connect_direct(
    host: &str,
    port: u16,
    allow: &(dyn Fn(IpAddr) -> bool + Send + Sync),
) -> Result<TcpStream> {
    let addresses = resolve(host, port, allow).await?;
    let mut last_error = None;
    for address in addresses {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(err)) => last_error = Some(err),
            Err(_) => {
                last_error = Some(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "direct connect timed out",
                ));
            }
        }
    }
    Err(last_error
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("no allowed address for {host}")))
}

async fn resolve(
    host: &str,
    port: u16,
    allow: &(dyn Fn(IpAddr) -> bool + Send + Sync),
) -> Result<Vec<SocketAddr>> {
    let resolved = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port)))
        .await
        .context("direct DNS lookup timed out")?
        .with_context(|| format!("could not resolve {host} for a direct connection"))?;
    let addresses: Vec<SocketAddr> = resolved.filter(|addr| allow(addr.ip())).collect();
    if addresses.is_empty() {
        bail!("no allowed address for {host}");
    }
    Ok(addresses)
}

/// SOCKS5 UDP ASSOCIATE relayed directly. Datagrams are forwarded from
/// one upstream socket; replies are wrapped with their source address.
/// Fragmented datagrams (FRAG != 0) are dropped, as reassembly is not
/// implemented. The association ends when the TCP control connection
/// closes (or the caller cuts it on a Pause transition).
pub(super) async fn udp_associate(
    client: &mut TcpStream,
    allow: impl Fn(IpAddr) -> bool + Send + Sync,
) -> Result<()> {
    let peer = client.peer_addr().context("SOCKS client address")?;
    let bind_ip: IpAddr = if peer.is_ipv6() {
        Ipv6Addr::UNSPECIFIED.into()
    } else {
        Ipv4Addr::UNSPECIFIED.into()
    };
    let relay = UdpSocket::bind(SocketAddr::new(bind_ip, 0))
        .await
        .context("failed to bind the direct UDP relay")?;
    // One upstream socket per address family: a client on IPv4 may
    // still ask for IPv6 destinations (and vice versa). Either family
    // may be unavailable on the host; the other still relays.
    let upstream_v4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok();
    let upstream_v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).await.ok();
    if upstream_v4.is_none() && upstream_v6.is_none() {
        bail!("failed to bind a direct UDP upstream socket");
    }
    // Tell the client where to send datagrams: our relay port on the
    // address it already uses to reach us.
    let mut bound = relay.local_addr()?;
    if let Ok(local) = client.local_addr() {
        bound.set_ip(local.ip());
    }
    send_reply(client, 0x00, Some(bound)).await?;

    let mut client_udp: Option<SocketAddr> = None;
    let mut cache: HashMap<(String, u16), SocketAddr> = HashMap::new();
    let mut from_client = vec![0u8; 64 * 1024];
    let mut from_upstream_v4 = vec![0u8; 64 * 1024];
    let mut from_upstream_v6 = vec![0u8; 64 * 1024];
    let mut control = [0u8; 1];
    loop {
        tokio::select! {
            read = client.read(&mut control) => {
                // EOF or stray bytes on the control connection end the
                // association, per RFC 1928.
                let _ = read;
                return Ok(());
            }
            received = relay.recv_from(&mut from_client) => {
                let Ok((len, source)) = received else { continue };
                // Only the TCP client's own address may use the relay.
                if source.ip() != peer.ip() {
                    continue;
                }
                if client_udp.is_none() {
                    client_udp = Some(source);
                } else if client_udp != Some(source) {
                    continue;
                }
                let Some((host, port, payload)) = parse_udp_header(&from_client[..len]) else {
                    continue;
                };
                let destination = match resolve_cached(&mut cache, &host, port, &allow).await {
                    Ok(address) => address,
                    Err(_) => continue,
                };
                let upstream = if destination.is_ipv6() {
                    upstream_v6.as_ref()
                } else {
                    upstream_v4.as_ref()
                };
                if let Some(upstream) = upstream {
                    let _ = upstream.send_to(payload, destination).await;
                }
            }
            received = async {
                match &upstream_v4 {
                    Some(socket) => socket.recv_from(&mut from_upstream_v4).await,
                    None => std::future::pending().await,
                }
            } => {
                let Ok((len, source)) = received else { continue };
                if let Some(target) = client_udp {
                    let mut datagram = udp_header(source);
                    datagram.extend_from_slice(&from_upstream_v4[..len]);
                    let _ = relay.send_to(&datagram, target).await;
                }
            }
            received = async {
                match &upstream_v6 {
                    Some(socket) => socket.recv_from(&mut from_upstream_v6).await,
                    None => std::future::pending().await,
                }
            } => {
                let Ok((len, source)) = received else { continue };
                if let Some(target) = client_udp {
                    let mut datagram = udp_header(source);
                    datagram.extend_from_slice(&from_upstream_v6[..len]);
                    let _ = relay.send_to(&datagram, target).await;
                }
            }
        }
    }
}

async fn resolve_cached(
    cache: &mut HashMap<(String, u16), SocketAddr>,
    host: &str,
    port: u16,
    allow: &(dyn Fn(IpAddr) -> bool + Send + Sync),
) -> Result<SocketAddr> {
    if let Some(address) = cache.get(&(host.to_owned(), port)) {
        return Ok(*address);
    }
    let address = resolve(host, port, allow).await?[0];
    if cache.len() < 256 {
        cache.insert((host.to_owned(), port), address);
    }
    Ok(address)
}

/// Parse a SOCKS5 UDP header, returning host, port and payload.
fn parse_udp_header(datagram: &[u8]) -> Option<(String, u16, &[u8])> {
    if datagram.len() < 4 || datagram[0] != 0 || datagram[1] != 0 || datagram[2] != 0 {
        // RSV must be zero and FRAG != 0 (fragmentation) is dropped.
        return None;
    }
    let (host, rest) = match datagram[3] {
        0x01 => {
            let raw: [u8; 4] = datagram.get(4..8)?.try_into().ok()?;
            (Ipv4Addr::from(raw).to_string(), &datagram[8..])
        }
        0x03 => {
            let len = *datagram.get(4)? as usize;
            if len == 0 {
                return None;
            }
            let raw = datagram.get(5..5 + len)?;
            (String::from_utf8(raw.to_vec()).ok()?, &datagram[5 + len..])
        }
        0x04 => {
            let raw: [u8; 16] = datagram.get(4..20)?.try_into().ok()?;
            (Ipv6Addr::from(raw).to_string(), &datagram[20..])
        }
        _ => return None,
    };
    if rest.len() < 2 {
        return None;
    }
    let port = u16::from_be_bytes([rest[0], rest[1]]);
    if port == 0 {
        return None;
    }
    Some((host, port, &rest[2..]))
}

fn udp_header(source: SocketAddr) -> Vec<u8> {
    let mut header = vec![0, 0, 0];
    match source.ip() {
        IpAddr::V4(ip) => {
            header.push(0x01);
            header.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            header.push(0x04);
            header.extend_from_slice(&ip.octets());
        }
    }
    header.extend_from_slice(&source.port().to_be_bytes());
    header
}

struct Request {
    command: u8,
    host: String,
    port: u16,
}

async fn negotiate(
    client: &mut TcpStream,
    credentials: Option<(&str, &str)>,
) -> Result<Request> {
    let mut greeting = [0u8; 2];
    client
        .read_exact(&mut greeting)
        .await
        .context("failed to read the SOCKS greeting")?;
    if greeting[0] != 0x05 {
        bail!("unsupported SOCKS version {}", greeting[0]);
    }
    if greeting[1] == 0 {
        bail!("client offered no authentication methods");
    }
    let mut methods = vec![0u8; greeting[1] as usize];
    client.read_exact(&mut methods).await?;

    match credentials {
        Some((username, password)) => {
            if !methods.contains(&0x02) {
                let _ = client.write_all(&[0x05, 0xff]).await;
                bail!("client did not offer username/password authentication");
            }
            client.write_all(&[0x05, 0x02]).await?;
            authenticate(client, username, password).await?;
        }
        None => {
            if !methods.contains(&0x00) {
                let _ = client.write_all(&[0x05, 0xff]).await;
                bail!("client did not offer no-authentication");
            }
            client.write_all(&[0x05, 0x00]).await?;
        }
    }
    read_request(client).await
}

async fn authenticate(client: &mut TcpStream, username: &str, password: &str) -> Result<()> {
    let mut header = [0u8; 2];
    client.read_exact(&mut header).await?;
    if header[0] != 0x01 {
        bail!("unsupported username/password auth version {}", header[0]);
    }
    let user = read_bytes(client, header[1] as usize).await?;
    let mut password_len = [0u8; 1];
    client.read_exact(&mut password_len).await?;
    let pass = read_bytes(client, password_len[0] as usize).await?;
    let ok = constant_time_eq(&user, username.as_bytes())
        & constant_time_eq(&pass, password.as_bytes());
    client.write_all(&[0x01, u8::from(!ok)]).await?;
    if !ok {
        bail!("SOCKS authentication failed");
    }
    Ok(())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    for i in 0..left.len().max(right.len()) {
        diff |= usize::from(left.get(i).copied().unwrap_or(0) ^ right.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

async fn read_request(client: &mut TcpStream) -> Result<Request> {
    let mut header = [0u8; 4];
    client
        .read_exact(&mut header)
        .await
        .context("failed to read the SOCKS request")?;
    if header[0] != 0x05 {
        bail!("unsupported SOCKS version {}", header[0]);
    }
    let host = match header[3] {
        0x01 => {
            let mut raw = [0u8; 4];
            client.read_exact(&mut raw).await?;
            Ipv4Addr::from(raw).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await?;
            if len[0] == 0 {
                let _ = send_reply(client, 0x01, None).await;
                bail!("empty SOCKS domain name");
            }
            String::from_utf8(read_bytes(client, len[0] as usize).await?)
                .context("SOCKS domain is not valid UTF-8")?
        }
        0x04 => {
            let mut raw = [0u8; 16];
            client.read_exact(&mut raw).await?;
            Ipv6Addr::from(raw).to_string()
        }
        atyp => {
            let _ = send_reply(client, 0x08, None).await;
            bail!("unsupported SOCKS address type {atyp}");
        }
    };
    let mut port = [0u8; 2];
    client.read_exact(&mut port).await?;
    let port = u16::from_be_bytes(port);
    // UDP ASSOCIATE commonly carries 0.0.0.0:0; only CONNECT needs a
    // real destination port.
    if header[1] == 0x01 && port == 0 {
        let _ = send_reply(client, 0x01, None).await;
        bail!("SOCKS destination port is zero");
    }
    Ok(Request {
        command: header[1],
        host,
        port,
    })
}

async fn read_bytes(client: &mut TcpStream, len: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    client.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn send_reply(client: &mut TcpStream, code: u8, bound: Option<SocketAddr>) -> Result<()> {
    let mut reply = vec![0x05, code, 0x00];
    match bound {
        Some(SocketAddr::V6(addr)) => {
            reply.push(0x04);
            reply.extend_from_slice(&addr.ip().octets());
            reply.extend_from_slice(&addr.port().to_be_bytes());
        }
        Some(SocketAddr::V4(addr)) => {
            reply.push(0x01);
            reply.extend_from_slice(&addr.ip().octets());
            reply.extend_from_slice(&addr.port().to_be_bytes());
        }
        None => reply.extend_from_slice(&[0x01, 0, 0, 0, 0, 0, 0]),
    }
    client.write_all(&reply).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_file_presence_is_the_pause_signal() {
        let dir = std::env::temp_dir().join(format!("duru-pause-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let flag = dir.join("pause.flag");
        let _ = std::fs::remove_file(&flag);
        assert!(!paused_from_file(&flag));
        std::fs::write(&flag, b"").unwrap();
        assert!(paused_from_file(&flag));
        std::fs::remove_file(&flag).unwrap();
        assert!(!paused_from_file(&flag));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn internal_addr_is_loopback_and_differs_from_public() {
        let public: SocketAddr = "127.0.0.1:19050".parse().unwrap();
        let internal = internal_addr(public).unwrap();
        assert!(internal.ip().is_loopback());
        assert_ne!(internal.port(), public.port());
        assert_ne!(internal.port(), 0);
    }

    #[tokio::test]
    async fn wait_transition_resolves_on_both_edges() {
        let (tx, rx) = watch::channel(false);
        let waiter = tokio::spawn(wait_transition(rx.clone(), false));
        tx.send_replace(true);
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("pause edge did not resolve")
            .unwrap();
        let waiter = tokio::spawn(wait_transition(rx, true));
        tx.send_replace(false);
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .expect("resume edge did not resolve")
            .unwrap();
    }

    async fn echo_target() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (mut read, mut write) = stream.into_split();
                    let _ = tokio::io::copy(&mut read, &mut write).await;
                });
            }
        });
        addr
    }

    /// SOCKS5 CONNECT through `front` to `target`; returns the stream
    /// after a successful reply.
    async fn socks_connect(front: SocketAddr, target: SocketAddr) -> TcpStream {
        let mut client = TcpStream::connect(front).await.unwrap();
        client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut greeting = [0u8; 2];
        client.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [0x05, 0x00]);
        let SocketAddr::V4(target) = target else {
            panic!("test target is IPv4");
        };
        let mut request = vec![0x05, 0x01, 0x00, 0x01];
        request.extend_from_slice(&target.ip().octets());
        request.extend_from_slice(&target.port().to_be_bytes());
        client.write_all(&request).await.unwrap();
        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0x00, "direct CONNECT was refused: {reply:?}");
        client
    }

    async fn assert_cut(client: &mut TcpStream, what: &str) {
        let mut buf = [0u8; 4];
        match tokio::time::timeout(Duration::from_secs(2), client.read(&mut buf)).await {
            Ok(Ok(0)) => {}
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
            other => panic!("{what} was not cut on transition: {other:?}"),
        }
    }

    #[tokio::test]
    async fn front_relay_goes_direct_while_paused_and_cuts_on_transitions() {
        let target = echo_target().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let front = listener.local_addr().unwrap();
        let (tx, rx) = watch::channel(false);
        let relay = tokio::spawn(serve_front(listener, target, rx));

        // Resumed: the raw stream reaches the engine port untouched.
        let mut client = TcpStream::connect(front).await.unwrap();
        client.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");

        // Pausing cuts the established engine session...
        tx.send_replace(true);
        assert_cut(&mut client, "engine session").await;
        drop(client);

        // ...and new SOCKS sessions relay directly to the destination.
        let mut direct = socks_connect(front, target).await;
        direct.write_all(b"direct").await.unwrap();
        let mut buf = [0u8; 6];
        direct.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"direct");

        // Resuming cuts the direct session too, so the application
        // rebuilds it through the VPN.
        tx.send_replace(false);
        assert_cut(&mut direct, "direct session").await;
        drop(direct);

        // Resumed again: engine path works on the same listener.
        let mut client = TcpStream::connect(front).await.unwrap();
        client.write_all(b"pong").await.unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"pong");

        relay.abort();
    }

    async fn tagged_echo_target(tag: &'static [u8]) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let _ = stream.write_all(tag).await;
                    let (mut read, mut write) = stream.into_split();
                    let _ = tokio::io::copy(&mut read, &mut write).await;
                });
            }
        });
        addr
    }

    async fn read_tag(client: &mut TcpStream, tag: &[u8]) {
        let mut got = vec![0u8; tag.len()];
        tokio::time::timeout(Duration::from_secs(2), client.read_exact(&mut got))
            .await
            .expect("tag read timed out")
            .unwrap();
        assert_eq!(got, tag);
    }

    #[tokio::test]
    async fn front_relay_swaps_target_without_rebinding_and_cuts_sessions() {
        let first = tagged_echo_target(b"one").await;
        let second = tagged_echo_target(b"two").await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let front = listener.local_addr().unwrap();
        let (target_tx, target_rx) = watch::channel(first);
        let (_pause_tx, pause_rx) = watch::channel(false);
        let relay = tokio::spawn(serve_front_watch(listener, target_rx, pause_rx));

        let mut client = TcpStream::connect(front).await.unwrap();
        read_tag(&mut client, b"one").await;
        client.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");

        // Swapping the target keeps the listener and cuts established
        // sessions so new connections land on the new core.
        target_tx.send_replace(second);
        assert_cut(&mut client, "session on swapped target").await;
        drop(client);

        let mut client = TcpStream::connect(front).await.unwrap();
        read_tag(&mut client, b"two").await;
        client.write_all(b"pong").await.unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"pong");

        relay.abort();
    }

    #[tokio::test]
    async fn direct_udp_associate_relays_datagrams() {
        // UDP echo destination.
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            while let Ok((len, source)) = echo.recv_from(&mut buf).await {
                let _ = echo.send_to(&buf[..len], source).await;
            }
        });

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let front = listener.local_addr().unwrap();
        let (_tx, rx) = watch::channel(true);
        let relay = tokio::spawn(serve_front(listener, echo_addr, rx));

        let mut control = TcpStream::connect(front).await.unwrap();
        control.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut greeting = [0u8; 2];
        control.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [0x05, 0x00]);
        control
            .write_all(&[0x05, 0x03, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        control.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0x00, "UDP ASSOCIATE was refused: {reply:?}");
        let relay_addr = SocketAddr::from((
            Ipv4Addr::new(reply[4], reply[5], reply[6], reply[7]),
            u16::from_be_bytes([reply[8], reply[9]]),
        ));

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut datagram = udp_header(echo_addr);
        datagram.extend_from_slice(b"udp-direct");
        match client.send_to(&datagram, relay_addr).await {
            Ok(_) => {}
            // Some sandboxes forbid UDP sends entirely (EPERM even on
            // loopback); the handshake above still verified ASSOCIATE.
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                eprintln!("skipping UDP relay assertions: {err}");
                drop(control);
                relay.abort();
                return;
            }
            Err(err) => panic!("UDP send failed: {err}"),
        }
        let mut buf = [0u8; 2048];
        let (len, _source) = tokio::time::timeout(
            Duration::from_secs(2),
            client.recv_from(&mut buf),
        )
        .await
        .expect("no UDP reply through the direct relay")
        .unwrap();
        let (host, port, payload) = parse_udp_header(&buf[..len]).expect("reply header");
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, echo_addr.port());
        assert_eq!(payload, b"udp-direct");

        // Fragmented datagrams are dropped, not relayed.
        let mut fragmented = datagram.clone();
        fragmented[2] = 1;
        client.send_to(&fragmented, relay_addr).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(300), client.recv_from(&mut buf))
                .await
                .is_err(),
            "fragmented datagram must be dropped"
        );

        drop(control);
        relay.abort();
    }

    #[test]
    fn udp_header_round_trip_and_fragment_drop() {
        let source: SocketAddr = "203.0.113.7:53".parse().unwrap();
        let mut datagram = udp_header(source);
        datagram.extend_from_slice(b"payload");
        let (host, port, payload) = parse_udp_header(&datagram).unwrap();
        assert_eq!((host.as_str(), port, payload), ("203.0.113.7", 53, b"payload".as_slice()));
        datagram[2] = 0x80;
        assert!(parse_udp_header(&datagram).is_none());
    }
}
