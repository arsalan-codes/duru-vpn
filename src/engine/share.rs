//! Pair & Share: an authenticated local proxy for devices on the same LAN.
//!
//! One TCP port serves both HTTP proxies (`CONNECT` and plain HTTP requests)
//! and SOCKS5. Every session must authenticate with the pairing credentials and
//! is relayed through the engine's loopback SOCKS listener, so shared clients
//! use the active VPN route. During desktop Pause (direct internet, engine
//! warm) shared sessions relay directly instead, with the same
//! authentication and the same destination policy: loopback, private,
//! link-local and other non-public destinations are rejected before
//! connecting, and hostnames are filtered again after resolution so a
//! direct session cannot reach the LAN.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional_with_sizes};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tracing::{debug, warn};

/// Upper bound on concurrent Pair & Share sessions. Sharing is meant for a few
/// nearby devices, not as an open public proxy.
pub const MAX_SESSIONS: usize = 64;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const HEAD_LIMIT: usize = 32 * 1024;
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);
const RELAY_BUFFER: usize = 64 * 1024;

/// Where the gateway relays authenticated client requests while resumed:
/// the loopback SOCKS listener of the active engine. While paused the
/// gateway dials destinations directly instead.
#[derive(Debug, Clone)]
pub struct Upstream {
    pub addr: SocketAddr,
    pub username: String,
    pub password: Option<String>,
}

/// Credentials that nearby devices must present to use the shared proxy.
#[derive(Debug, Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

struct ClientGuard(Arc<AtomicUsize>);

impl ClientGuard {
    fn new(clients: Arc<AtomicUsize>) -> Self {
        clients.fetch_add(1, Ordering::Relaxed);
        Self(clients)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Serves the Pair & Share protocol on an already-bound listener.
pub struct Server {
    upstream: Upstream,
    credentials: Credentials,
    clients: Arc<AtomicUsize>,
}

/// A negotiated Pair & Share session: a TCP relay stream, or a direct
/// UDP association to serve on the control connection itself.
enum Session {
    Relay(TcpStream),
    UdpAssociate,
}

impl Server {
    pub fn new(upstream: Upstream, credentials: Credentials, clients: Arc<AtomicUsize>) -> Self {
        Self {
            upstream,
            credentials,
            clients,
        }
    }

    /// Accept sessions until the task is cancelled. Dropping the future aborts
    /// every active relay because they live in a JoinSet.
    pub async fn serve(self: Arc<Self>, listener: TcpListener) -> Result<()> {
        let mut sessions = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    match accepted {
                        Ok((socket, _peer)) => {
                            while sessions.try_join_next().is_some() {}
                            if sessions.len() >= MAX_SESSIONS {
                                drop(socket);
                                debug!(limit = MAX_SESSIONS, "Pair & Share session limit reached");
                                continue;
                            }
                            // Capture the Pause state at accept time:
                            // paused sessions relay direct, resumed
                            // sessions use the VPN, and a transition
                            // cuts the session either way.
                            let paused = super::pause::is_paused();
                            let state = super::pause::receiver();
                            let server = self.clone();
                            sessions.spawn(async move {
                                let _guard = ClientGuard::new(server.clients.clone());
                                if let Err(err) = server.handle(socket, paused, state).await {
                                    debug!(error = %err, "Pair & Share session closed");
                                }
                            });
                        }
                        Err(err) => {
                            warn!(error = %err, "failed to accept a Pair & Share connection");
                            tokio::time::sleep(ACCEPT_BACKOFF).await;
                        }
                    }
                }
                Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
            }
        }
    }

    async fn handle(
        self: Arc<Self>,
        mut socket: TcpStream,
        paused: bool,
        state: tokio::sync::watch::Receiver<bool>,
    ) -> Result<()> {
        let _ = socket.set_nodelay(true);
        let session = tokio::select! {
            session = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
                let mut first = [0u8; 1];
                if socket.peek(&mut first).await? == 0 {
                    bail!("client closed before sending a request");
                }
                if first[0] == 0x05 {
                    self.negotiate_socks(&mut socket, paused).await
                } else {
                    self.negotiate_http(&mut socket, paused)
                        .await
                        .map(Session::Relay)
                }
            }) => session.context("Pair & Share handshake timed out")??,
            _ = super::pause::wait_transition(state.clone(), paused) => {
                bail!("desktop Pause changed during the Pair & Share handshake");
            }
        };

        match session {
            Session::Relay(mut upstream) => {
                tokio::select! {
                    result = copy_bidirectional_with_sizes(
                        &mut socket,
                        &mut upstream,
                        RELAY_BUFFER,
                        RELAY_BUFFER,
                    ) => {
                        let (up, down) = result.context("Pair & Share relay failed")?;
                        debug!(up, down, paused, "Pair & Share session finished");
                        Ok(())
                    }
                    _ = super::pause::wait_transition(state, paused) => {
                        debug!(paused, "Pair & Share session cut by a desktop Pause transition");
                        Ok(())
                    }
                }
            }
            // Authenticated SOCKS5 UDP ASSOCIATE while paused: relayed
            // directly, public destinations only. Pair & Share has no
            // UDP relay while resumed, so negotiate_socks refuses it
            // there as before.
            Session::UdpAssociate => {
                tokio::select! {
                    result = super::pause::udp_associate(&mut socket, public_ip) => result,
                    _ = super::pause::wait_transition(state, paused) => {
                        debug!("Pair & Share UDP association cut by desktop Resume");
                        Ok(())
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // SOCKS5
    // -----------------------------------------------------------------------

    async fn negotiate_socks(&self, socket: &mut TcpStream, paused: bool) -> Result<Session> {
        let mut greeting = [0u8; 2];
        socket.read_exact(&mut greeting).await?;
        if greeting[0] != 0x05 {
            bail!("unsupported SOCKS version {}", greeting[0]);
        }
        let count = greeting[1] as usize;
        if count == 0 {
            let _ = socket.write_all(&[0x05, 0xff]).await;
            bail!("client offered no SOCKS authentication methods");
        }
        let mut methods = vec![0u8; count];
        socket.read_exact(&mut methods).await?;
        if !methods.contains(&0x02) {
            let _ = socket.write_all(&[0x05, 0xff]).await;
            bail!("Pair & Share requires username/password authentication");
        }
        socket.write_all(&[0x05, 0x02]).await?;

        let mut auth_header = [0u8; 2];
        socket.read_exact(&mut auth_header).await?;
        if auth_header[0] != 0x01 {
            let _ = socket.write_all(&[0x01, 0x01]).await;
            bail!("unsupported SOCKS auth version {}", auth_header[0]);
        }
        let mut username = vec![0u8; auth_header[1] as usize];
        socket.read_exact(&mut username).await?;
        let mut password_len = [0u8; 1];
        socket.read_exact(&mut password_len).await?;
        let mut password = vec![0u8; password_len[0] as usize];
        socket.read_exact(&mut password).await?;
        if !credentials_match(&username, &password, &self.credentials) {
            let _ = socket.write_all(&[0x01, 0x01]).await;
            bail!("Pair & Share authentication failed");
        }
        socket.write_all(&[0x01, 0x00]).await?;

        let mut header = [0u8; 4];
        socket.read_exact(&mut header).await?;
        if header[0] != 0x05 {
            bail!("unsupported SOCKS request version {}", header[0]);
        }
        if header[1] != 0x01 && !(paused && header[1] == 0x03) {
            let _ = socks_reply(socket, 0x07).await;
            bail!("unsupported SOCKS command {}", header[1]);
        }
        let host = match header[3] {
            0x01 => {
                let mut raw = [0u8; 4];
                socket.read_exact(&mut raw).await?;
                Ipv4Addr::from(raw).to_string()
            }
            0x03 => {
                let mut len = [0u8; 1];
                socket.read_exact(&mut len).await?;
                if len[0] == 0 {
                    let _ = socks_reply(socket, 0x08).await;
                    bail!("empty SOCKS domain name");
                }
                let mut raw = vec![0u8; len[0] as usize];
                socket.read_exact(&mut raw).await?;
                String::from_utf8(raw).context("SOCKS domain is not valid UTF-8")?
            }
            0x04 => {
                let mut raw = [0u8; 16];
                socket.read_exact(&mut raw).await?;
                Ipv6Addr::from(raw).to_string()
            }
            atyp => {
                let _ = socks_reply(socket, 0x08).await;
                bail!("unsupported SOCKS address type {atyp}");
            }
        };
        let mut port_raw = [0u8; 2];
        socket.read_exact(&mut port_raw).await?;
        let port = u16::from_be_bytes(port_raw);
        if header[1] == 0x03 {
            // UDP ASSOCIATE (paused only, checked above): the request
            // address is advisory; every datagram destination is
            // filtered to public addresses in the relay itself.
            return Ok(Session::UdpAssociate);
        }
        if port == 0 {
            let _ = socks_reply(socket, 0x01).await;
            bail!("SOCKS destination port is zero");
        }
        if !destination_allowed(&host) {
            let _ = socks_reply(socket, 0x02).await;
            bail!("destination blocked by Pair & Share policy");
        }
        match self.connect_destination(&host, port, paused).await {
            Ok(upstream) => {
                socks_reply(socket, 0x00).await?;
                Ok(Session::Relay(upstream))
            }
            Err(err) => {
                let _ = socks_reply(socket, 0x01).await;
                Err(err)
            }
        }
    }

    /// Dial the destination through the VPN while resumed, or directly
    /// (public addresses only) while desktop Pause is engaged.
    async fn connect_destination(
        &self,
        host: &str,
        port: u16,
        paused: bool,
    ) -> Result<TcpStream> {
        if paused {
            super::pause::connect_direct(host, port, &public_ip)
                .await
                .context("direct connection failed")
        } else {
            self.connect_upstream(host, port)
                .await
                .context("upstream VPN proxy failed")
        }
    }

    // -----------------------------------------------------------------------
    // HTTP proxy (CONNECT and plain HTTP)
    // -----------------------------------------------------------------------

    async fn negotiate_http(&self, socket: &mut TcpStream, paused: bool) -> Result<TcpStream> {
        let head = read_http_head(socket).await?;
        let text = std::str::from_utf8(&head).map_err(|_| anyhow::anyhow!("HTTP request is not UTF-8"))?;
        let mut lines = text.split("\r\n");
        let request_line = lines.next().unwrap_or_default();
        let parts: Vec<&str> = request_line.split_whitespace().collect();
        if parts.len() != 3 {
            let _ = http_error(socket, "400 Bad Request", "", "Malformed proxy request").await;
            bail!("malformed HTTP proxy request line");
        }
        let raw_method = parts[0];
        let method = raw_method.to_ascii_uppercase();
        let target = parts[1];
        let version = parts[2];
        if !version.starts_with("HTTP/1.") {
            let _ = http_error(socket, "400 Bad Request", "", "Unsupported HTTP version").await;
            bail!("unsupported HTTP version");
        }
        let mut headers = Vec::new();
        for line in lines.filter(|line| !line.is_empty()) {
            let Some((name, value)) = line.split_once(':') else {
                let _ = http_error(socket, "400 Bad Request", "", "Malformed proxy header").await;
                bail!("malformed HTTP proxy header");
            };
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }

        if !http_authorized(&headers, &self.credentials) {
            let _ = http_error(
                socket,
                "407 Proxy Authentication Required",
                "Proxy-Authenticate: Basic realm=\"Duru VPN Pair & Share\", charset=\"UTF-8\"\r\n",
                "Proxy authentication required",
            )
            .await;
            bail!("HTTP proxy authentication failed");
        }

        if method == "CONNECT" {
            let (host, port) = match split_host_port(target, 443) {
                Ok(value) => value,
                Err(err) => {
                    let _ = http_error(socket, "400 Bad Request", "", "Invalid CONNECT target").await;
                    return Err(err);
                }
            };
            if !destination_allowed(&host) {
                let _ = http_error(socket, "403 Forbidden", "", "Local or private destinations are blocked").await;
                bail!("destination blocked by Pair & Share policy");
            }
            let upstream = match self.connect_destination(&host, port, paused).await {
                Ok(stream) => stream,
                Err(err) => {
                    let _ = http_error(socket, "502 Bad Gateway", "", "Could not connect to the destination").await;
                    return Err(err);
                }
            };
            socket
                .write_all(b"HTTP/1.1 200 Connection Established\r\nProxy-Agent: Duru VPN Pair & Share\r\n\r\n")
                .await?;
            return Ok(upstream);
        }

        let (host, port, origin_target, host_header) =
            match parse_http_target(target, &headers) {
                Ok(value) => value,
                Err(err) => {
                    let _ = http_error(socket, "400 Bad Request", "", "Only HTTP proxy requests are supported").await;
                    return Err(err);
                }
            };
        if !destination_allowed(&host) {
            let _ = http_error(socket, "403 Forbidden", "", "Local or private destinations are blocked").await;
            bail!("destination blocked by Pair & Share policy");
        }
        let mut upstream = match self.connect_destination(&host, port, paused).await {
            Ok(stream) => stream,
            Err(err) => {
                let _ = http_error(socket, "502 Bad Gateway", "", "Could not connect to the destination").await;
                return Err(err);
            }
        };

        // Rewrite the proxy request into a single origin-form request with
        // Connection: close. This handles header/body forwarding without
        // letting a client tunnel arbitrary bytes through an unauthenticated
        // keep-alive state machine.
        let mut rewritten = Vec::with_capacity(head.len() + 64);
        rewritten.extend_from_slice(format!("{raw_method} {origin_target} {version}\r\n").as_bytes());
        for (name, value) in &headers {
            if name.eq_ignore_ascii_case("host")
                || name.eq_ignore_ascii_case("proxy-authorization")
                || name.eq_ignore_ascii_case("proxy-connection")
                || name.eq_ignore_ascii_case("connection")
                || name.eq_ignore_ascii_case("keep-alive")
            {
                continue;
            }
            rewritten.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        rewritten.extend_from_slice(format!("Host: {host_header}\r\n").as_bytes());
        rewritten.extend_from_slice(b"Connection: close\r\n\r\n");
        upstream.write_all(&rewritten).await?;
        Ok(upstream)
    }

    // -----------------------------------------------------------------------
    // Upstream loopback SOCKS5
    // -----------------------------------------------------------------------

    async fn connect_upstream(&self, host: &str, port: u16) -> Result<TcpStream> {
        let mut stream = TcpStream::connect(self.upstream.addr)
            .await
            .context("cannot reach the local VPN proxy")?;
        let _ = stream.set_nodelay(true);

        let method = if self.upstream.password.is_some() { 0x02 } else { 0x00 };
        stream.write_all(&[0x05, 0x01, method]).await?;
        let mut choice = [0u8; 2];
        stream.read_exact(&mut choice).await?;
        if choice[0] != 0x05 {
            bail!("upstream SOCKS version mismatch");
        }
        match choice[1] {
            0x00 => {}
            0x02 => {
                let password = self.upstream.password.as_deref().unwrap_or_default();
                if password.is_empty() {
                    bail!("upstream SOCKS requested authentication");
                }
                let user = self.upstream.username.as_bytes();
                let pass = password.as_bytes();
                if user.len() > 255 || pass.len() > 255 {
                    bail!("upstream SOCKS credentials are too long");
                }
                let mut auth = Vec::with_capacity(3 + user.len() + pass.len());
                auth.push(0x01);
                auth.push(user.len() as u8);
                auth.extend_from_slice(user);
                auth.push(pass.len() as u8);
                auth.extend_from_slice(pass);
                stream.write_all(&auth).await?;
                let mut reply = [0u8; 2];
                stream.read_exact(&mut reply).await?;
                if reply != [0x01, 0x00] {
                    bail!("upstream SOCKS authentication failed");
                }
            }
            other => bail!("upstream SOCKS chose unsupported auth method {other}"),
        }

        let mut request = vec![0x05, 0x01, 0x00];
        if let Ok(v4) = host.parse::<Ipv4Addr>() {
            request.push(0x01);
            request.extend_from_slice(&v4.octets());
        } else if let Ok(v6) = host.parse::<Ipv6Addr>() {
            request.push(0x04);
            request.extend_from_slice(&v6.octets());
        } else {
            let bytes = host.as_bytes();
            if bytes.is_empty() || bytes.len() > 255 {
                bail!("invalid destination hostname");
            }
            request.push(0x03);
            request.push(bytes.len() as u8);
            request.extend_from_slice(bytes);
        }
        request.extend_from_slice(&port.to_be_bytes());
        stream.write_all(&request).await?;

        let mut head = [0u8; 4];
        stream.read_exact(&mut head).await?;
        if head[0] != 0x05 {
            bail!("upstream SOCKS reply version mismatch");
        }
        if head[1] != 0x00 {
            bail!("upstream proxy rejected the destination (SOCKS code {})", head[1]);
        }
        let skip = match head[3] {
            0x01 => 4,
            0x04 => 16,
            0x03 => {
                let mut len = [0u8; 1];
                stream.read_exact(&mut len).await?;
                len[0] as usize
            }
            other => bail!("invalid upstream SOCKS address type {other}"),
        };
        let mut rest = vec![0u8; skip + 2];
        stream.read_exact(&mut rest).await?;
        Ok(stream)
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    let max = left.len().max(right.len());
    for index in 0..max {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        diff |= usize::from(a ^ b);
    }
    diff == 0
}

fn credentials_match(username: &[u8], password: &[u8], expected: &Credentials) -> bool {
    let user_ok = constant_time_eq(username, expected.username.as_bytes());
    let pass_ok = constant_time_eq(password, expected.password.as_bytes());
    user_ok & pass_ok
}

fn http_authorized(headers: &[(String, String)], expected: &Credentials) -> bool {
    let Some((_, value)) = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("proxy-authorization"))
    else {
        return false;
    };
    let mut parts = value.trim().splitn(2, char::is_whitespace);
    let scheme = parts.next().unwrap_or_default();
    let token = parts.next().unwrap_or_default().trim();
    if !scheme.eq_ignore_ascii_case("Basic") || token.is_empty() {
        return false;
    }
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(token) else {
        return false;
    };
    let Some(colon) = decoded.iter().position(|byte| *byte == b':') else {
        return false;
    };
    let (username, rest) = decoded.split_at(colon);
    credentials_match(username, &rest[1..], expected)
}

async fn read_http_head(socket: &mut TcpStream) -> Result<Vec<u8>> {
    let mut buffer = Vec::with_capacity(512);
    loop {
        let byte = socket
            .read_u8()
            .await
            .context("failed to read HTTP proxy headers")?;
        buffer.push(byte);
        if buffer.len() > HEAD_LIMIT {
            bail!("HTTP proxy headers are too large");
        }
        if buffer.len() >= 4 && &buffer[buffer.len() - 4..] == b"\r\n\r\n" {
            return Ok(buffer);
        }
    }
}

async fn http_error(
    socket: &mut TcpStream,
    status: &str,
    extra_headers: &str,
    body: &str,
) -> Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await?;
    Ok(())
}

fn parse_port(raw: &str) -> Result<u16> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        bail!("invalid port {raw:?}");
    }
    let port: u16 = raw.parse().context("invalid port")?;
    if port == 0 {
        bail!("port must be nonzero");
    }
    Ok(port)
}

fn split_host_port(authority: &str, default_port: u16) -> Result<(String, u16)> {
    let authority = authority.trim();
    if authority.is_empty() {
        bail!("missing destination authority");
    }
    let (host, port) = if authority.starts_with('[') {
        let end = authority
            .find(']')
            .ok_or_else(|| anyhow::anyhow!("missing closing host bracket"))?;
        let host = &authority[1..end];
        let rest = &authority[end + 1..];
        let port = if rest.is_empty() {
            default_port
        } else if let Some(raw) = rest.strip_prefix(':') {
            parse_port(raw)?
        } else {
            bail!("invalid bracketed host");
        };
        (host.to_owned(), port)
    } else {
        match authority.matches(':').count() {
            0 => (authority.to_owned(), default_port),
            1 => {
                let (host, raw) = authority
                    .split_once(':')
                    .ok_or_else(|| anyhow::anyhow!("invalid destination"))?;
                (host.to_owned(), parse_port(raw)?)
            }
            _ => bail!("invalid destination host"),
        }
    };
    if host.is_empty()
        || host.contains('@')
        || host
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        bail!("invalid destination host");
    }
    Ok((host, port))
}

fn parse_http_target(
    target: &str,
    headers: &[(String, String)],
) -> Result<(String, u16, String, String)> {
    if target.starts_with('/') {
        let host_header = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow::anyhow!("origin-form proxy request has no Host header"))?;
        if host_header.contains('/') || host_header.contains('@') {
            bail!("invalid Host header");
        }
        let (host, port) = split_host_port(&host_header, 80)?;
        return Ok((host, port, target.to_owned(), host_header));
    }
    let url = url::Url::parse(target).context("invalid proxy request URL")?;
    if url.scheme() != "http" {
        bail!("only http:// proxy requests and CONNECT are supported");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("credentials in proxy targets are not allowed");
    }
    let host = match url.host() {
        Some(url::Host::Domain(name)) => name.to_owned(),
        Some(url::Host::Ipv4(ip)) => ip.to_string(),
        Some(url::Host::Ipv6(ip)) => ip.to_string(),
        None => bail!("proxy request has no host"),
    };
    let port = url.port_or_known_default().unwrap_or(80);
    let mut origin = url.path().to_owned();
    if origin.is_empty() {
        origin.push('/');
    }
    if let Some(query) = url.query() {
        origin.push('?');
        origin.push_str(query);
    }
    let host_header = match url.host() {
        Some(url::Host::Ipv6(ip)) if port != 80 => format!("[{ip}]:{port}"),
        Some(url::Host::Ipv6(ip)) => format!("[{ip}]"),
        _ if port == 80 => host.clone(),
        _ => format!("{host}:{port}"),
    };
    Ok((host, port, origin, host_header))
}

/// Reject loopback, private, link-local, multicast, documentation and other
/// non-public destinations. Public hostnames are resolved by the VPN exit, not
/// on this device, so literal IPs are the only local-address risk here.
fn destination_allowed(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return false;
    }
    if trimmed
        .bytes()
        .any(|byte| byte <= 0x20 || byte >= 0x7f || matches!(byte, b'/' | b'\\' | b'@' | b'[' | b']'))
    {
        return false;
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return public_ip(ip);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower == "local"
        || lower.ends_with(".local")
    {
        return false;
    }
    lower.contains('.')
        && !lower.starts_with('.')
        && !lower.ends_with('.')
        && !lower.contains("..")
        && lower
            .split('.')
            .all(|label| !label.is_empty() && label.len() <= 63)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.octets()[0] == 0
                || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
                || (v4.octets()[0] == 192 && v4.octets()[1] == 0 && v4.octets()[2] == 0)
                || v4.octets()[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00 // unique local
                || (first & 0xffc0) == 0xfe80 // link local
                || (first & 0xffc0) == 0xfec0 // site local
                || (first == 0x2001 && v6.segments()[1] == 0x0db8)) // documentation
        }
    }
}

async fn socks_reply(socket: &mut TcpStream, code: u8) -> Result<()> {
    socket
        .write_all(&[0x05, code, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials() -> Credentials {
        Credentials {
            username: "duru".to_owned(),
            password: "ABCD-EFGH-JKLM-NPQR".to_owned(),
        }
    }

    fn upstream(addr: SocketAddr) -> Upstream {
        Upstream {
            addr,
            username: "up-user".to_owned(),
            password: None,
        }
    }

    async fn start_share(
        upstream_addr: SocketAddr,
        upstream_password: Option<&str>,
    ) -> (SocketAddr, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let clients = Arc::new(AtomicUsize::new(0));
        let mut up = upstream(upstream_addr);
        up.password = upstream_password.map(str::to_owned);
        let server = Arc::new(Server::new(up, credentials(), clients.clone()));
        let task = tokio::spawn(async move {
            let _ = server.serve(listener).await;
        });
        (addr, clients, task)
    }

    fn socks_auth(username: &str, password: &str) -> Vec<u8> {
        let mut buffer = vec![0x01, username.len() as u8];
        buffer.extend_from_slice(username.as_bytes());
        buffer.push(password.len() as u8);
        buffer.extend_from_slice(password.as_bytes());
        buffer
    }

    fn basic(username: &str, password: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"))
    }

    /// A minimal upstream SOCKS5 server that echoes the relayed bytes.
    async fn mock_echo_upstream(require_auth: bool) -> (SocketAddr, tokio::task::JoinHandle<(String, u16)>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut greeting = [0u8; 2];
            socket.read_exact(&mut greeting).await.unwrap();
            let mut methods = vec![0u8; greeting[1] as usize];
            socket.read_exact(&mut methods).await.unwrap();
            if require_auth {
                assert!(methods.contains(&0x02));
                socket.write_all(&[0x05, 0x02]).await.unwrap();
                let mut auth_header = [0u8; 2];
                socket.read_exact(&mut auth_header).await.unwrap();
                let mut user = vec![0u8; auth_header[1] as usize];
                socket.read_exact(&mut user).await.unwrap();
                let mut pass_len = [0u8; 1];
                socket.read_exact(&mut pass_len).await.unwrap();
                let mut pass = vec![0u8; pass_len[0] as usize];
                socket.read_exact(&mut pass).await.unwrap();
                assert_eq!(user, b"up-user");
                assert_eq!(pass, b"up-pass");
                socket.write_all(&[0x01, 0x00]).await.unwrap();
            } else {
                socket.write_all(&[0x05, 0x00]).await.unwrap();
            }
            let mut header = [0u8; 4];
            socket.read_exact(&mut header).await.unwrap();
            let host = match header[3] {
                0x01 => {
                    let mut raw = [0u8; 4];
                    socket.read_exact(&mut raw).await.unwrap();
                    Ipv4Addr::from(raw).to_string()
                }
                0x03 => {
                    let mut len = [0u8; 1];
                    socket.read_exact(&mut len).await.unwrap();
                    let mut raw = vec![0u8; len[0] as usize];
                    socket.read_exact(&mut raw).await.unwrap();
                    String::from_utf8(raw).unwrap()
                }
                0x04 => {
                    let mut raw = [0u8; 16];
                    socket.read_exact(&mut raw).await.unwrap();
                    Ipv6Addr::from(raw).to_string()
                }
                other => panic!("unexpected atyp {other}"),
            };
            let mut port = [0u8; 2];
            socket.read_exact(&mut port).await.unwrap();
            socket
                .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            let mut buffer = [0u8; 32];
            loop {
                match socket.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if socket.write_all(&buffer[..read]).await.is_err() {
                            break;
                        }
                    }
                }
            }
            (host, u16::from_be_bytes(port))
        });
        (addr, task)
    }

    async fn connect_socks(
        proxy: SocketAddr,
        username: &str,
        password: &str,
        host: &str,
        port: u16,
    ) -> (TcpStream, Vec<u8>) {
        let mut client = TcpStream::connect(proxy).await.unwrap();
        client.write_all(&[0x05, 0x01, 0x02]).await.unwrap();
        let mut reply = [0u8; 2];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, [0x05, 0x02]);
        client
            .write_all(&socks_auth(username, password))
            .await
            .unwrap();
        let mut auth_reply = [0u8; 2];
        client.read_exact(&mut auth_reply).await.unwrap();
        assert_eq!(auth_reply, [0x01, 0x00]);
        let mut request = vec![0x05, 0x01, 0x00, 0x03, host.len() as u8];
        request.extend_from_slice(host.as_bytes());
        request.extend_from_slice(&port.to_be_bytes());
        client.write_all(&request).await.unwrap();
        let mut response = vec![0u8; 10];
        client.read_exact(&mut response).await.unwrap();
        (client, response)
    }

    async fn read_head(socket: &mut TcpStream) -> String {
        let mut buffer = Vec::new();
        loop {
            let byte = socket.read_u8().await.unwrap();
            buffer.push(byte);
            if buffer.ends_with(b"\r\n\r\n") {
                return String::from_utf8(buffer).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn socks5_requires_auth_and_relays_through_the_upstream_proxy() {
        let (upstream_addr, upstream_task) = mock_echo_upstream(false).await;
        let (share_addr, clients, share_task) = start_share(upstream_addr, None).await;

        // No-auth clients must be rejected.
        let mut anon = TcpStream::connect(share_addr).await.unwrap();
        anon.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut refuse = [0u8; 2];
        anon.read_exact(&mut refuse).await.unwrap();
        assert_eq!(refuse, [0x05, 0xff]);

        // Wrong password is rejected.
        let mut wrong = TcpStream::connect(share_addr).await.unwrap();
        wrong.write_all(&[0x05, 0x01, 0x02]).await.unwrap();
        let mut method = [0u8; 2];
        wrong.read_exact(&mut method).await.unwrap();
        assert_eq!(method, [0x05, 0x02]);
        wrong
            .write_all(&socks_auth("duru", "WRONG-CODE"))
            .await
            .unwrap();
        let mut denied = [0u8; 2];
        wrong.read_exact(&mut denied).await.unwrap();
        assert_eq!(denied, [0x01, 0x01]);

        // Correct credentials relay bytes to the mock upstream and back.
        let (mut client, response) =
            connect_socks(share_addr, "duru", "ABCD-EFGH-JKLM-NPQR", "example.com", 80).await;
        assert_eq!(response[0], 0x05);
        assert_eq!(response[1], 0x00);
        client.write_all(b"ping").await.unwrap();
        let mut echoed = [0u8; 4];
        client.read_exact(&mut echoed).await.unwrap();
        assert_eq!(&echoed, b"ping");
        assert_eq!(clients.load(Ordering::Relaxed), 1);
        drop(client);
        let (host, port) = upstream_task.await.unwrap();
        assert_eq!((host.as_str(), port), ("example.com", 80));

        share_task.abort();
    }

    #[tokio::test]
    async fn socks5_blocks_private_destinations_before_contacting_upstream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let (share_addr, _clients, share_task) = start_share(upstream_addr, None).await;
        let mut client = TcpStream::connect(share_addr).await.unwrap();
        client.write_all(&[0x05, 0x01, 0x02]).await.unwrap();
        let mut method = [0u8; 2];
        client.read_exact(&mut method).await.unwrap();
        client
            .write_all(&socks_auth("duru", "ABCD-EFGH-JKLM-NPQR"))
            .await
            .unwrap();
        let mut auth = [0u8; 2];
        client.read_exact(&mut auth).await.unwrap();
        // CONNECT 127.0.0.1:80
        client
            .write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0, 80])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0x02);
        assert!(
            tokio::time::timeout(Duration::from_millis(150), listener.accept())
                .await
                .is_err()
        );
        share_task.abort();
    }

    #[tokio::test]
    async fn http_connect_requires_auth_and_relays_through_upstream_auth() {
        let (upstream_addr, upstream_task) = mock_echo_upstream(true).await;
        let (share_addr, clients, share_task) = start_share(upstream_addr, Some("up-pass")).await;

        let mut missing = TcpStream::connect(share_addr).await.unwrap();
        missing
            .write_all(b"CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n")
            .await
            .unwrap();
        let head = read_head(&mut missing).await;
        assert!(head.starts_with("HTTP/1.1 407"), "{head}");
        assert!(head.contains("Proxy-Authenticate: Basic"));

        let mut client = TcpStream::connect(share_addr).await.unwrap();
        let request = format!(
            "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\nProxy-Authorization: Basic {}\r\n\r\n",
            basic("duru", "ABCD-EFGH-JKLM-NPQR")
        );
        client.write_all(request.as_bytes()).await.unwrap();
        let head = read_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        client.write_all(b"hello").await.unwrap();
        let mut echoed = [0u8; 5];
        client.read_exact(&mut echoed).await.unwrap();
        assert_eq!(&echoed, b"hello");
        assert_eq!(clients.load(Ordering::Relaxed), 1);
        drop(client);
        let (host, port) = upstream_task.await.unwrap();
        assert_eq!((host.as_str(), port), ("example.com", 443));
        share_task.abort();
    }

    #[tokio::test]
    async fn http_plain_proxy_rewrites_to_origin_form_and_strips_proxy_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = listener.local_addr().unwrap();
        let upstream_task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut greeting = [0u8; 2];
            socket.read_exact(&mut greeting).await.unwrap();
            let mut method = [0u8; 1];
            socket.read_exact(&mut method).await.unwrap();
            assert_eq!(method, [0x00]);
            socket.write_all(&[0x05, 0x00]).await.unwrap();
            let mut header = [0u8; 4];
            socket.read_exact(&mut header).await.unwrap();
            let mut len = [0u8; 1];
            socket.read_exact(&mut len).await.unwrap();
            let mut host = vec![0u8; len[0] as usize];
            socket.read_exact(&mut host).await.unwrap();
            let mut port = [0u8; 2];
            socket.read_exact(&mut port).await.unwrap();
            socket
                .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            let head = read_head(&mut socket).await;
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
            (
                String::from_utf8(host).unwrap(),
                u16::from_be_bytes(port),
                head,
            )
        });
        let (share_addr, _clients, share_task) = start_share(upstream_addr, None).await;

        let mut client = TcpStream::connect(share_addr).await.unwrap();
        let request = format!(
            "GET http://example.com/path?q=1 HTTP/1.1\r\nHost: example.com\r\nProxy-Authorization: Basic {}\r\nProxy-Connection: keep-alive\r\nUser-Agent: pair-test\r\n\r\n",
            basic("duru", "ABCD-EFGH-JKLM-NPQR")
        );
        client.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).await.unwrap();
        let response = String::from_utf8(response).unwrap();
        assert!(response.ends_with("\r\n\r\nok"), "{response}");

        let (host, port, head) = upstream_task.await.unwrap();
        assert_eq!((host.as_str(), port), ("example.com", 80));
        assert!(head.starts_with("GET /path?q=1 HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("Host: example.com\r\n"), "{head}");
        assert!(head.contains("Connection: close\r\n"), "{head}");
        assert!(!head.to_ascii_lowercase().contains("proxy-authorization"), "{head}");
        assert!(!head.to_ascii_lowercase().contains("proxy-connection"), "{head}");
        share_task.abort();
    }

    #[tokio::test]
    async fn http_blocks_local_targets_with_forbidden() {
        let (share_addr, _clients, share_task) = start_share("127.0.0.1:1".parse().unwrap(), None).await;
        let mut client = TcpStream::connect(share_addr).await.unwrap();
        let request = format!(
            "CONNECT 192.168.1.1:80 HTTP/1.1\r\nHost: 192.168.1.1:80\r\nProxy-Authorization: Basic {}\r\n\r\n",
            basic("duru", "ABCD-EFGH-JKLM-NPQR")
        );
        client.write_all(request.as_bytes()).await.unwrap();
        let head = read_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
        share_task.abort();
    }

    #[test]
    fn destination_policy_blocks_local_and_private_targets() {
        for blocked in [
            "localhost",
            "foo.localhost",
            "router.local",
            "127.0.0.1",
            "10.0.0.1",
            "172.16.4.2",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "example",
            "a..b",
            "bad host.com",
        ] {
            assert!(!destination_allowed(blocked), "{blocked} should be blocked");
        }
        for allowed in ["example.com", "api.ipify.org", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(destination_allowed(allowed), "{allowed} should be allowed");
        }
    }

    #[tokio::test]
    async fn paused_direct_connect_still_blocks_private_destinations() {
        // A listening loopback target must stay unreachable for shared
        // clients even when desktop Pause relays direct: the resolved
        // address is filtered, not just the requested hostname.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = listener.local_addr().unwrap();
        let server = Server::new(
            upstream(target),
            credentials(),
            Arc::new(AtomicUsize::new(0)),
        );
        let result = server
            .connect_destination("127.0.0.1", target.port(), true)
            .await;
        assert!(result.is_err(), "direct share session reached loopback");
    }
}
