use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use arti_client::TorClient;
use tokio::io::{copy_bidirectional_with_sizes, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing::{debug, info, warn};

use crate::config::{Config, ConnectMode};

use super::lanes::LaneSet;
use super::runtime::EngineRuntime;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Upper bound on concurrent relay sessions so a local or LAN client cannot
/// exhaust file descriptors or memory.
const MAX_SESSIONS: usize = 512;
/// Pause after a failed `accept()` (e.g. EMFILE/ENFILE) to avoid a busy loop.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    let max = left.len().max(right.len());
    for i in 0..max {
        let a = left.get(i).copied().unwrap_or(0);
        let b = right.get(i).copied().unwrap_or(0);
        diff |= usize::from(a ^ b);
    }
    diff == 0
}

fn credentials_match(
    username: &[u8],
    password: &[u8],
    expected_user: &[u8],
    expected_pass: &[u8],
) -> bool {
    // Evaluate both comparisons unconditionally and combine without
    // short-circuiting so timing does not reveal which field was wrong.
    let user_ok = constant_time_eq(username, expected_user);
    let pass_ok = constant_time_eq(password, expected_pass);
    user_ok & pass_ok
}

pub struct Server {
    client: Arc<TorClient<EngineRuntime>>,
    lanes: Arc<LaneSet>,
    cfg: Arc<Config>,
    password: Option<String>,
}

impl Server {
    pub fn new(
        client: Arc<TorClient<EngineRuntime>>,
        lanes: Arc<LaneSet>,
        cfg: Arc<Config>,
        password: Option<String>,
    ) -> Self {
        Self {
            client,
            lanes,
            cfg,
            password,
        }
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) -> Result<()> {
        // Keep session tasks in a JoinSet so dropping this future (shutdown or
        // abort) cancels every active relay instead of detaching it.
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    match accepted {
                        Ok((socket, _peer)) => {
                            while sessions.try_join_next().is_some() {}
                            if sessions.len() >= MAX_SESSIONS {
                                drop(socket);
                                debug!(limit = MAX_SESSIONS, "SOCKS session limit reached");
                                continue;
                            }
                            let server = self.clone();
                            sessions.spawn(async move {
                                if let Err(err) = server.handle(socket).await {
                                    debug!(error = %err, "SOCKS session closed with an error");
                                }
                            });
                        }
                        Err(err) => {
                            // A transient accept failure (EMFILE, ECONNABORTED,
                            // ...) must not tear down the whole SOCKS listener.
                            warn!(error = %err, "failed to accept a SOCKS connection");
                            tokio::time::sleep(ACCEPT_BACKOFF).await;
                        }
                    }
                }
                Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
            }
        }
    }

    async fn handle(self: Arc<Self>, mut socket: TcpStream) -> Result<()> {
        let _ = socket.set_nodelay(true);
        // Desktop Pause means direct internet with the engine warm:
        // authentication is negotiated exactly as usual, then the
        // session relays directly instead of through Tor. The state is
        // captured at accept time; a transition mid-handshake or
        // mid-session cuts the session so the application rebuilds it
        // on the newly selected path.
        let paused = super::pause::is_paused();
        let state = super::pause::receiver();

        let request = tokio::time::timeout(HANDSHAKE_TIMEOUT, self.negotiate(&mut socket))
            .await
            .context("SOCKS handshake timed out")??;

        if super::pause::is_paused() != paused {
            bail!("desktop Pause changed during the SOCKS handshake");
        }

        if self.cfg.log.log_targets {
            info!(host = %request.host, port = request.port, paused, "SOCKS request");
        } else {
            debug!(port = request.port, paused, "SOCKS request");
        }

        if paused {
            return tokio::select! {
                result = async {
                    match request.command {
                        0x01 => {
                            super::pause::direct_relay(
                                &mut socket,
                                &request.host,
                                request.port,
                                |_| true,
                            )
                            .await
                        }
                        // Tor carries no UDP; direct Pause honestly
                        // relays UDP ASSOCIATE instead of refusing it.
                        0x03 => super::pause::udp_associate(&mut socket, |_| true).await,
                        command => {
                            let _ = send_reply(&mut socket, 0x07).await;
                            bail!("unsupported SOCKS command {command}")
                        }
                    }
                } => result,
                _ = super::pause::wait_transition(state, true) => {
                    debug!("direct SOCKS session cut by desktop Resume");
                    Ok(())
                }
            };
        }

        if request.command != 0x01 {
            let _ = send_reply(&mut socket, 0x07).await;
            bail!("unsupported SOCKS command {}", request.command);
        }

        let optimistic = self.cfg.tor.connect_mode == ConnectMode::Optimistic;
        if optimistic {
            send_reply(&mut socket, 0x00).await?;
        }

        let session = async {
            let connect = self.lanes.connect(
                &self.client,
                &request.host,
                request.port,
                self.cfg.tor.connect_attempts,
                Duration::from_secs(self.cfg.tor.connect_timeout_s),
            );

            let (lane, stream) = match connect.await {
                Ok(stream) => stream,
                Err(err) => {
                    if !optimistic {
                        let _ = send_reply(&mut socket, 0x01).await;
                    }
                    // `return` here exits handle(), which is the same
                    // outcome as the session future resolving to Err.
                    return Err(err);
                }
            };

            if !optimistic {
                send_reply(&mut socket, 0x00).await?;
            }

            let mut stream = Box::pin(stream);
            // Larger relay buffers keep throughput up over high-latency
            // Tor circuits (tokio's default is 8 KiB per direction).
            let (up, down) =
                copy_bidirectional_with_sizes(&mut socket, &mut stream, 64 * 1024, 64 * 1024)
                    .await
                    .context("relaying data through Tor failed")?;
            debug!(lane, up, down, "SOCKS session finished");
            Ok(())
        };
        tokio::select! {
            result = session => result,
            _ = super::pause::wait_transition(state, false) => {
                debug!("SOCKS session cut by desktop Pause");
                Ok(())
            }
        }
    }

    async fn negotiate(&self, socket: &mut TcpStream) -> Result<Request> {
        let mut greeting = [0u8; 2];
        socket
            .read_exact(&mut greeting)
            .await
            .context("failed to read the SOCKS greeting")?;
        if greeting[0] != 0x05 {
            bail!("unsupported SOCKS version {}", greeting[0]);
        }

        let method_count = greeting[1] as usize;
        if method_count == 0 {
            bail!("client offered no authentication methods");
        }
        let mut methods = vec![0u8; method_count];
        socket.read_exact(&mut methods).await?;

        let required = if self.password.is_some() { 0x02 } else { 0x00 };
        if !methods.contains(&required) {
            let _ = socket.write_all(&[0x05, 0xff]).await;
            bail!("client did not offer the required authentication method");
        }
        socket.write_all(&[0x05, required]).await?;

        if required == 0x02 {
            self.authenticate(socket).await?;
        }

        read_request(socket).await
    }

    async fn authenticate(&self, socket: &mut TcpStream) -> Result<()> {
        let mut header = [0u8; 2];
        socket.read_exact(&mut header).await?;
        if header[0] != 0x01 {
            bail!("unsupported username/password auth version {}", header[0]);
        }

        let username = read_socks_bytes(socket, header[1] as usize).await?;
        let mut password_len = [0u8; 1];
        socket.read_exact(&mut password_len).await?;
        let password = read_socks_bytes(socket, password_len[0] as usize).await?;

        let expected = self.password.as_deref().unwrap_or_default();
        let ok = credentials_match(
            &username,
            &password,
            self.cfg.socks.username.as_bytes(),
            expected.as_bytes(),
        );

        socket
            .write_all(&[0x01, u8::from(!ok)])
            .await
            .context("failed to write the auth response")?;

        if !ok {
            bail!("SOCKS authentication failed");
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Request {
    command: u8,
    host: String,
    port: u16,
}

async fn read_request(socket: &mut TcpStream) -> Result<Request> {
    let mut header = [0u8; 4];
    socket
        .read_exact(&mut header)
        .await
        .context("failed to read the SOCKS request")?;

    if header[0] != 0x05 {
        bail!("unsupported SOCKS version {}", header[0]);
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
            let len = len[0] as usize;
            if len == 0 {
                let _ = send_reply(socket, 0x01).await;
                bail!("empty SOCKS domain name");
            }
            let raw = read_socks_bytes(socket, len).await?;
            String::from_utf8(raw).context("SOCKS domain is not valid UTF-8")?
        }
        0x04 => {
            let mut raw = [0u8; 16];
            socket.read_exact(&mut raw).await?;
            Ipv6Addr::from(raw).to_string()
        }
        atyp => {
            let _ = send_reply(socket, 0x08).await;
            bail!("unsupported SOCKS address type {atyp}");
        }
    };

    let mut port = [0u8; 2];
    socket.read_exact(&mut port).await?;
    let port = u16::from_be_bytes(port);
    // UDP ASSOCIATE commonly carries 0.0.0.0:0; only CONNECT needs a
    // real destination port.
    if header[1] == 0x01 && port == 0 {
        let _ = send_reply(socket, 0x01).await;
        bail!("SOCKS destination port is zero");
    }

    Ok(Request {
        command: header[1],
        host,
        port,
    })
}

async fn read_socks_bytes(socket: &mut TcpStream, len: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    socket.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn send_reply(socket: &mut TcpStream, code: u8) -> Result<()> {
    // VER, REP, RSV, ATYP=IPv4, BND.ADDR=0.0.0.0, BND.PORT=0
    socket
        .write_all(&[0x05, code, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_require_both_fields_to_match() {
        assert!(credentials_match(b"duru-vpn", b"secret", b"duru-vpn", b"secret"));
        assert!(!credentials_match(b"other", b"secret", b"duru-vpn", b"secret"));
        assert!(!credentials_match(b"duru-vpn", b"wrong", b"duru-vpn", b"secret"));
        assert!(!credentials_match(b"", b"", b"duru-vpn", b"secret"));
        assert!(!credentials_match(b"duru-vpn-longer", b"secret", b"duru-vpn", b"secret"));
    }
}
