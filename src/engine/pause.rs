//! Desktop Pause: a fail-closed traffic gate controlled by a flag file.
//!
//! The desktop UI pauses by creating `pause.flag` next to the status file
//! (see [`crate::config::Config::pause_file_path`]) and resumes by removing
//! it. A watcher polls the file and publishes the state process-wide; every
//! SOCKS entry point we own checks it:
//!
//! * the built-in Tor SOCKS server ([`super::socks`]),
//! * the managed front relay in front of every sidecar engine
//!   ([`super::psiphon::supervise`], Aether), which binds the public SOCKS
//!   port while the sidecar itself listens on a private loopback port,
//! * the Auto winner relay ([`super::smart`]) and Pair & Share
//!   ([`super::share`]).
//!
//! Because the TUN front-ends (tun2proxy on Linux, sing-box on Windows)
//! forward into that same public SOCKS port, pausing also stops system
//! tunnel traffic for every engine. The engine itself stays up and warm;
//! new sessions are refused promptly and established relay sessions are
//! cut, so nothing falls back to a direct connection.
//!
//! NOTE on semantics: the user's recorded choice for Android Pause was
//! "direct internet, engine stays warm, Resume reconnects fast", but the
//! shipped Android packet gate is fail-closed and that choice has not been
//! re-confirmed. Desktop Pause deliberately matches the shipped
//! fail-closed behavior; it does not silently switch the user to direct
//! traffic. Changing this needs an explicit new choice from the user.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing::info;

static PAUSED: AtomicBool = AtomicBool::new(false);
static STATE: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);

/// How often the watcher polls the pause flag file.
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Upper bound on concurrent front-relay sessions.
const MAX_FRONT_SESSIONS: usize = 1024;

/// Whether desktop Pause is currently engaged.
pub fn is_paused() -> bool {
    PAUSED.load(Ordering::Acquire)
}

/// Subscribe to pause transitions (used to cut established sessions).
pub fn receiver() -> watch::Receiver<bool> {
    STATE.subscribe()
}

fn set_paused(paused: bool) {
    if PAUSED.swap(paused, Ordering::AcqRel) != paused {
        STATE.send_replace(paused);
        if paused {
            info!("desktop Pause engaged: refusing new SOCKS sessions (fail-closed)");
        } else {
            info!("desktop Pause released: SOCKS sessions accepted again");
        }
    }
}

/// The flag file is the whole protocol: present means paused. A directory
/// or unreadable path is treated as "not paused" only when it does not
/// exist; anything that exists at the path engages Pause (fail-closed).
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
/// makes Pause (and only Pause) able to gate sidecar traffic.
pub fn internal_addr(public: SocketAddr) -> Result<SocketAddr> {
    let ip = if public.ip().is_loopback() {
        public.ip()
    } else {
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
    };
    for _ in 0..8 {
        let listener = std::net::TcpListener::bind(SocketAddr::new(ip, 0))
            .context("failed to reserve a private SOCKS port for the engine")?;
        let addr = listener.local_addr()?;
        if addr.port() != public.port() {
            return Ok(addr);
        }
    }
    anyhow::bail!("could not reserve a private SOCKS port for the engine")
}

/// Resolve once Pause is engaged. Returns immediately if it already is.
pub async fn wait_paused(mut state: watch::Receiver<bool>) {
    if *state.borrow() {
        return;
    }
    let _ = state.wait_for(|paused| *paused).await;
}

/// Managed SOCKS front relay: accepts on the public listener and forwards
/// to the engine's private SOCKS port, refusing (and cutting) sessions
/// while paused. This is a plain TCP relay; the SOCKS handshake itself is
/// spoken by the engine behind it, so authentication and UDP ASSOCIATE
/// control messages pass through unchanged. (UDP relay payloads negotiated
/// with a sidecar still flow directly to that sidecar's UDP port; only
/// new associations are gated, via their TCP control connection.)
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
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (client, _peer) = accepted.context("failed to accept a SOCKS connection")?;
                while sessions.try_join_next().is_some() {}
                if *state.borrow() || sessions.len() >= MAX_FRONT_SESSIONS {
                    // Fail closed and promptly: the client sees a closed
                    // connection and can retry after Resume.
                    drop(client);
                    continue;
                }
                let state = state.clone();
                sessions.spawn(async move {
                    relay_session(client, target, state).await;
                });
            }
            Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
        }
    }
}

async fn relay_session(mut client: TcpStream, target: SocketAddr, state: watch::Receiver<bool>) {
    let _ = client.set_nodelay(true);
    let mut server = match TcpStream::connect(target).await {
        Ok(server) => server,
        Err(_) => return,
    };
    let _ = server.set_nodelay(true);
    // Cut established sessions when Pause engages, matching the Android
    // packet gate; otherwise a long-lived download would keep flowing.
    tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
        _ = wait_paused(state) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

    #[tokio::test]
    async fn front_relay_gates_new_and_established_sessions() {
        let target = echo_target().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let front = listener.local_addr().unwrap();
        let (tx, rx) = watch::channel(false);
        let relay = tokio::spawn(serve_front(listener, target, rx));

        // Unpaused: traffic flows.
        let mut client = TcpStream::connect(front).await.unwrap();
        client.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");

        // Pausing cuts the established session.
        tx.send_replace(true);
        let cut = tokio::time::timeout(Duration::from_secs(2), client.read(&mut buf))
            .await
            .expect("established session was not cut on pause")
            .unwrap();
        assert_eq!(cut, 0, "established session must close when Pause engages");
        drop(client);

        // Paused: new sessions are refused promptly (closed, not queued).
        let mut refused = TcpStream::connect(front).await.unwrap();
        let _ = refused.write_all(b"ping").await;
        // Closed promptly: clean EOF or RST (unread data was in flight),
        // but never queued and never echoed back.
        match tokio::time::timeout(Duration::from_secs(2), refused.read(&mut buf))
            .await
            .expect("paused session was queued instead of refused")
        {
            Ok(0) => {}
            Ok(n) => panic!("paused session received {n} bytes"),
            Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset),
        }
        drop(refused);

        // Resumed: traffic flows again on the same listener.
        tx.send_replace(false);
        let mut client = TcpStream::connect(front).await.unwrap();
        client.write_all(b"pong").await.unwrap();
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"pong");

        relay.abort();
    }
}
