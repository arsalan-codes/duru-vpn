//! A per-tunnel gate for Android. Keep the VPN routes, forwarder and engine
//! alive. Consume packets during a pause so they cannot queue for replay.
use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Clone, Default)]
pub struct PacketGate(Arc<AtomicBool>);

impl PacketGate {
    pub fn pause(&self, paused: bool) {
        self.0.store(paused, Ordering::Release);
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
            if buf.filled().len() == start || !self.gate.0.load(Ordering::Acquire) {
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
        if self.gate.0.load(Ordering::Acquire) {
            return Poll::Ready(Ok(data.len()));
        }
        Pin::new(&mut self.device).poll_write(cx, data)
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
        // IPv4 / UDP A query for example.com, entirely inside virtual DNS.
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
    }
}
