//! Arti runtime wiring for TUN mode.
//!
//! When TUN mode is on, all system traffic is routed into the TUN device. The
//! engine's own connections to Tor relays and directory mirrors must bypass
//! that route (otherwise they would loop back into our SOCKS listener), so
//! every TCP socket Arti opens is tagged with `SO_MARK` and a policy rule
//! sends marked packets through the normal routing table.

use std::io;
use std::net::SocketAddr;
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::os::fd::AsRawFd;

use anyhow::{Context, Result};
use async_trait::async_trait;
use tor_rtcompat::{
    CompoundRuntime, NetStreamProvider, PreferredRuntime, RuntimeSubstExt, TcpConnectOptions,
    TcpListenOptions,
};

/// Socket mark for the engine's own Tor traffic (relays, directory mirrors).
/// Must match the value used by `engine::tun`.
pub const ENGINE_MARK: u32 = 0x7a01;

/// The runtime type used by the engine. It is [`PreferredRuntime`] with a
/// TCP provider that can tag sockets with a firewall mark.
pub type EngineRuntime = CompoundRuntime<
    PreferredRuntime,
    PreferredRuntime,
    PreferredRuntime,
    MarkedTcpProvider,
    PreferredRuntime,
    PreferredRuntime,
    PreferredRuntime,
>;

/// Acquire the current runtime and optionally mark its TCP sockets.
pub fn create(mark: Option<u32>) -> Result<EngineRuntime> {
    create_with_proxy(mark, None)
}

/// The mark that will actually be applied. `SO_MARK` exists on Linux and
/// Android only; on Windows the TUN front-end bypasses engine processes
/// by name instead, so a requested mark is a no-op there rather than a
/// hard failure on every Tor connection.
fn effective_mark(mark: Option<u32>) -> Option<u32> {
    if cfg!(any(target_os = "linux", target_os = "android")) {
        mark
    } else {
        None
    }
}

pub fn create_with_proxy(mark: Option<u32>, upstream: Option<SocketAddr>) -> Result<EngineRuntime> {
    let base = PreferredRuntime::current().context("failed to acquire the async runtime")?;
    let provider = MarkedTcpProvider {
        inner: base.clone(),
        upstream,
        mark: effective_mark(mark),
    };
    Ok(base.with_tcp_provider(provider))
}

/// A TCP provider that sets `SO_MARK` on every outgoing socket before it
/// connects. Listening sockets are delegated to the wrapped runtime.
#[derive(Clone)]
pub struct MarkedTcpProvider {
    inner: PreferredRuntime,
    upstream: Option<SocketAddr>,
    mark: Option<u32>,
}

#[async_trait]
impl NetStreamProvider<SocketAddr> for MarkedTcpProvider {
    type Stream = <PreferredRuntime as NetStreamProvider<SocketAddr>>::Stream;
    type Listener = <PreferredRuntime as NetStreamProvider<SocketAddr>>::Listener;
    type ConnectOptions = TcpConnectOptions;
    type ListenOptions = TcpListenOptions;

    async fn connect(
        &self,
        addr: &SocketAddr,
        options: &Self::ConnectOptions,
    ) -> io::Result<Self::Stream> {
        let target = self.upstream.unwrap_or(*addr);
        let socket = if target.is_ipv4() {
            tokio::net::TcpSocket::new_v4()?
        } else {
            tokio::net::TcpSocket::new_v6()?
        };

        let common = options.common();
        if let Some(size) = common.send_buffer_size().as_ref().copied() {
            let size = u32::try_from(size).unwrap_or(u32::MAX);
            socket.set_send_buffer_size(size)?;
        }
        if let Some(size) = common.recv_buffer_size().as_ref().copied() {
            let size = u32::try_from(size).unwrap_or(u32::MAX);
            socket.set_recv_buffer_size(size)?;
        }

        if let Some(mark) = self.mark {
            // `effective_mark` already drops the mark where SO_MARK does
            // not exist; keep the connect path a no-op there too, never
            // an error, so Tor still dials on Windows.
            #[cfg(any(target_os = "linux", target_os = "android"))]
            set_socket_mark(socket.as_raw_fd(), mark)?;
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            let _ = mark;
        }

        let mut stream = socket.connect(target).await?;
        if self.upstream.is_some() {
            tokio::time::timeout(
                std::time::Duration::from_secs(30),
                connect_via_socks(&mut stream, *addr),
            )
            .await??;
        }
        Ok(stream.into())
    }

    async fn listen(
        &self,
        addr: &SocketAddr,
        options: &Self::ListenOptions,
    ) -> io::Result<Self::Listener> {
        self.inner.listen(addr, options).await
    }
}

async fn connect_via_socks(
    stream: &mut tokio::net::TcpStream,
    target: SocketAddr,
) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream.write_all(&[5, 1, 0]).await?;
    let mut response = [0; 258];
    stream.read_exact(&mut response[..2]).await?;
    if response[..2] != [5, 0] {
        return Err(io::Error::other("SOCKS authentication failed"));
    }
    let mut request = vec![5, 1, 0];
    match target {
        SocketAddr::V4(v) => {
            request.push(1);
            request.extend(v.ip().octets());
        }
        SocketAddr::V6(v) => {
            request.push(4);
            request.extend(v.ip().octets());
        }
    }
    request.extend(target.port().to_be_bytes());
    stream.write_all(&request).await?;
    stream.read_exact(&mut response[..4]).await?;
    if response[..3] != [5, 0, 0] {
        return Err(io::Error::other("Chain rejected Tor connection"));
    }
    let len = match response[3] {
        1 => 4,
        4 => 16,
        3 => stream.read_u8().await? as usize,
        _ => return Err(io::Error::other("Invalid SOCKS address")),
    };
    stream.read_exact(&mut response[..len + 2]).await?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_socket_mark(fd: impl AsRawFd, mark: u32) -> io::Result<()> {
    let value = mark as libc::c_int;
    // SAFETY: `value` is a valid int buffer for the duration of the call and
    // the file descriptor belongs to the socket being configured.
    let rc = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_MARK,
            (&value as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_mark_is_a_no_op_without_so_mark() {
        // Linux/Android keep the requested mark; Windows (and anything
        // else without SO_MARK) drops it so Tor dials unmarked instead
        // of failing every connection.
        let expected = if cfg!(any(target_os = "linux", target_os = "android")) {
            Some(ENGINE_MARK)
        } else {
            None
        };
        assert_eq!(effective_mark(Some(ENGINE_MARK)), expected);
        assert_eq!(effective_mark(None), None);
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn marking_a_socket_requires_privileges_or_succeeds() {
        // In an unprivileged test process this returns EPERM; inside a user
        // namespace (or with CAP_NET_ADMIN) it succeeds.
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        match set_socket_mark(socket.as_raw_fd(), ENGINE_MARK) {
            Ok(()) => {}
            Err(err) => assert_eq!(
                err.kind(),
                io::ErrorKind::PermissionDenied,
                "unexpected error: {err}"
            ),
        }
    }
}
