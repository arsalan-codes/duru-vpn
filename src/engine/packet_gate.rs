//! A per-tunnel gate for Android. Keep the VPN routes, forwarder and engine
//! alive. Consume packets during a pause so they cannot queue for replay.
use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Default)]
struct State {
    paused: AtomicBool,
    rx: AtomicU64,
    tx: AtomicU64,
    packets: AtomicU64,
}

#[derive(Clone, Default)]
pub struct PacketGate(Arc<State>);

impl PacketGate {
    pub fn pause(&self, paused: bool) {
        self.0.paused.store(paused, Ordering::Release);
    }

    /// IP traffic from the apps' perspective, without outer tunnel overhead.
    /// The counters are scoped to this TUN, independent of the physical link.
    pub fn counters(&self) -> [u64; 3] {
        let state = &self.0;
        [
            state.rx.load(Ordering::Relaxed),
            state.tx.load(Ordering::Relaxed),
            state.packets.load(Ordering::Relaxed),
        ]
    }

    pub fn wrap<D>(&self, device: D) -> GatedTun<D> {
        GatedTun {
            device,
            gate: self.clone(),
        }
    }
}

pub struct GatedTun<D> {
    device: D,
    gate: PacketGate,
}

impl<D: AsyncRead + Unpin> AsyncRead for GatedTun<D> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let start = buf.filled().len();
        // Yield under a flood so cancellation and other sessions can run.
        for _ in 0..16 {
            std::task::ready!(Pin::new(&mut self.device).poll_read(cx, buf))?;
            let bytes = buf.filled().len() - start;
            if bytes == 0 {
                return Poll::Ready(Ok(()));
            }
            if !self.gate.0.paused.load(Ordering::Acquire) {
                self.gate.0.tx.fetch_add(bytes as u64, Ordering::Relaxed);
                self.gate.0.packets.fetch_add(1, Ordering::Relaxed);
                return Poll::Ready(Ok(()));
            }
            buf.set_filled(start);
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

impl<D: AsyncWrite + Unpin> AsyncWrite for GatedTun<D> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.gate.0.paused.load(Ordering::Acquire) {
            return Poll::Ready(Ok(data.len()));
        }
        let n = std::task::ready!(Pin::new(&mut self.device).poll_write(cx, data))?;
        if n > 0 {
            self.gate.0.rx.fetch_add(n as u64, Ordering::Relaxed);
            self.gate.0.packets.fetch_add(1, Ordering::Relaxed);
        }
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.device).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.device).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
    use tokio::time::{Duration, timeout};

    fn dns_query() -> [u8; 57] {
        // IPv4 / UDP A query for example.com, to the virtual gateway.
        let mut query = [
            0x45, 0, 0, 57, 0, 1, 0, 0, 64, 17, 0, 0, 10, 111, 222, 1, 10, 111, 222, 2, 195, 80, 0,
            53, 0, 37, 0, 0, 0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7, b'e', b'x', b'a', b'm', b'p',
            b'l', b'e', 3, b'c', b'o', b'm', 0, 0, 1, 0, 1,
        ];
        let sum: u32 = query[..20]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|w| u16::from_be_bytes(*w) as u32)
            .sum();
        query[10..12].copy_from_slice(&(!(((sum & 65535) + (sum >> 16)) as u16)).to_be_bytes());
        query
    }

    #[tokio::test]
    async fn resolver_queries_travel_over_tcp_to_the_selected_server_via_socks() {
        use clap::Parser;
        use tokio::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = format!("socks5://{}", listener.local_addr().unwrap());
        let args = tun2proxy::Args::try_parse_from([
            "tun2proxy",
            "--proxy",
            &proxy,
            "--dns",
            "over-tcp",
            "--dns-addr",
            "9.9.9.9",
        ])
        .unwrap();
        let (mut peer, device) = duplex(4096);
        let token = tun2proxy::CancellationToken::new();
        let task = tokio::spawn(tun2proxy::run(
            PacketGate::default().wrap(device),
            1500,
            args,
            token.clone(),
        ));
        let query = dns_query();
        peer.write_all(&query).await.unwrap();
        timeout(Duration::from_secs(3), async {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_eq!(socket.read_u8().await.unwrap(), 5);
            let mut methods = vec![0; usize::from(socket.read_u8().await.unwrap())];
            socket.read_exact(&mut methods).await.unwrap();
            assert!(methods.contains(&0));
            socket.write_all(&[5, 0]).await.unwrap();
            let mut connect = [0; 10];
            socket.read_exact(&mut connect).await.unwrap();
            assert_eq!(connect, [5, 1, 0, 1, 9, 9, 9, 9, 0, 53]);
            socket
                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 53])
                .await
                .unwrap();
            let len = socket.read_u16().await.unwrap();
            assert_eq!(usize::from(len), query.len() - 28);
            let mut data = vec![0; usize::from(len)];
            socket.read_exact(&mut data).await.unwrap();
            assert_eq!(data, &query[28..]);
        })
        .await
        .unwrap();
        token.cancel();
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn virtual_dns_survives_pause_on_the_same_forwarder() {
        use clap::Parser;
        let args = tun2proxy::Args::try_parse_from([
            "tun2proxy",
            "--proxy",
            "socks5://127.0.0.1:19050",
            "--dns",
            "virtual",
            "--mtu",
            "1500",
            "--ipv6-enabled",
        ])
        .unwrap();
        let gate = PacketGate::default();
        let (mut peer, device) = duplex(4096);
        let token = tun2proxy::CancellationToken::new();
        let task = tokio::spawn(tun2proxy::run(gate.wrap(device), 1500, args, token.clone()));
        let mut query = dns_query();
        let mut response = [0; 1500];
        for id in 1..=3 {
            gate.pause(id == 2);
            query[29] = id;
            peer.write_all(&query).await.unwrap();
            if id == 2 {
                assert!(
                    timeout(Duration::from_millis(100), peer.read(&mut response))
                        .await
                        .is_err()
                );
            } else {
                let size = timeout(Duration::from_secs(2), peer.read(&mut response))
                    .await
                    .unwrap()
                    .unwrap();
                assert!(size > query.len());
                assert_eq!(response[29], id);
                assert_ne!(response[30] & 0x80, 0);
            }
        }
        let [rx, tx, packets] = gate.counters();
        assert_eq!(tx, 2 * query.len() as u64);
        assert!(rx > tx);
        assert_eq!(packets, 4);
        token.cancel();
        timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn pause_drops_both_directions_and_resumes_on_same_device() {
        let gate = PacketGate::default();
        let (mut peer, device) = duplex(64);
        let mut tun = gate.wrap(device);
        for i in 0..100 {
            gate.pause(true);
            peer.write_all(&[1]).await.unwrap();
            tun.write_all(&[2]).await.unwrap();
            let mut buf = [0; 1];
            let mut read = ReadBuf::new(&mut buf);
            let mut cx = Context::from_waker(std::task::Waker::noop());
            assert!(
                Pin::new(&mut tun)
                    .poll_read(&mut cx, &mut read)
                    .is_pending()
            );
            assert!(read.filled().is_empty());
            gate.pause(false);
            peer.write_all(&[i]).await.unwrap();
            tun.write_all(&[i]).await.unwrap();
            assert_eq!(tun.read_u8().await.unwrap(), i);
            assert_eq!(peer.read_u8().await.unwrap(), i);
        }
        gate.pause(true);
        assert!(
            timeout(Duration::from_millis(10), tun.read_u8())
                .await
                .is_err()
        );
        peer.shutdown().await.unwrap();
        assert_eq!(tun.read(&mut [0]).await.unwrap(), 0);
        tun.shutdown().await.unwrap();
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(gate.counters(), [100, 100, 200]);
        assert_eq!(PacketGate::default().counters(), [0; 3]);
    }
}
