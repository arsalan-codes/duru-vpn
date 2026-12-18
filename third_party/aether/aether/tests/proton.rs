//! Exercise the real Proton process with a local WireGuard peer and optional SOCKS carrier.
use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, UdpSocket},
    time::timeout,
};

#[tokio::test]
async fn standalone() {
    timeout(Duration::from_secs(12), exercise(false, false))
        .await
        .unwrap();
}
#[tokio::test]
async fn chained_and_carrier_loss() {
    timeout(Duration::from_secs(12), exercise(true, false))
        .await
        .unwrap();
}
#[tokio::test]
async fn carrier_refusal() {
    timeout(Duration::from_secs(5), exercise(true, true))
        .await
        .unwrap();
}

async fn exercise(chained: bool, refuse: bool) {
    let outer = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let inner = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let client = StaticSecret::from([9; 32]);
    let server = StaticSecret::from([11; 32]);
    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_aether"));
    cmd.arg("--torbor-proton")
        .arg(inner.to_string())
        .env_remove("AETHER_UPSTREAM");
    if chained {
        cmd.arg(outer.local_addr().unwrap().to_string());
    }
    let endpoint = if chained && !refuse {
        "192.0.2.1:51820".to_string()
    } else {
        relay.local_addr().unwrap().to_string()
    };
    let config = serde_json::json!({"private":client.to_bytes(),"public":PublicKey::from(&server).to_bytes(),
 "ipv4":"10.2.0.2","ipv6":null,"dns":"10.2.0.1","endpoint":endpoint,"mtu":1280,"keepalive":25});
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .await
        .unwrap();
    let control = if chained {
        let (mut sock, _) = outer.accept().await.unwrap();
        let mut buf = [0; 10];
        sock.read_exact(&mut buf[..3]).await.unwrap();
        assert_eq!(&buf[..3], &[5, 1, 0]);
        sock.write_all(&[5, 0]).await.unwrap();
        sock.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf[..4], &[5, 3, 0, 1]);
        if refuse {
            sock.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            assert!(!child.wait().await.unwrap().success());
            assert!(
                timeout(Duration::from_millis(100), relay.recv_from(&mut buf))
                    .await
                    .is_err()
            );
            return;
        }
        let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
        reply.extend(relay.local_addr().unwrap().port().to_be_bytes());
        sock.write_all(&reply).await.unwrap();
        Some(sock)
    } else {
        None
    };
    let peer = tokio::spawn(async move {
        let mut wg = Tunn::new(server, PublicKey::from(&client), None, None, 1, None);
        let mut buf = vec![0; 65536];
        let mut data = vec![0; 65536];
        let mut encrypted = vec![0; 65536];
        let mut probes = 0;
        let header = if chained { 10 } else { 0 };
        loop {
            let (n, from) = relay.recv_from(&mut buf).await.unwrap();
            if chained {
                assert_eq!(&buf[..10], &[0, 0, 0, 1, 192, 0, 2, 1, 202, 108]);
            }
            let send = match wg.decapsulate(None, &buf[header..n], &mut data) {
                TunnResult::WriteToNetwork(out) => out.to_vec(),
                TunnResult::WriteToTunnelV4(packet, _) => {
                    assert_eq!(packet[9], 17);
                    assert_eq!(&packet[12..16], &[10, 2, 0, 2]);
                    if packet[22..24] == [0, 53] {
                        assert_eq!(&packet[16..20], &[10, 2, 0, 1]);
                        probes += 1;
                    } else {
                        assert!(probes >= 2);
                        assert_eq!(&packet[28..], b"torbor-test");
                    }
                    for i in 12..16 {
                        packet.swap(i, i + 4);
                    }
                    packet.swap(20, 22);
                    packet.swap(21, 23);
                    match wg.encapsulate(packet, &mut encrypted) {
                        TunnResult::WriteToNetwork(out) => out.to_vec(),
                        _ => panic!("Missing encrypted response"),
                    }
                }
                TunnResult::Done => continue,
                _ => panic!("Unexpected WireGuard packet"),
            };
            let mut reply = buf[..header].to_vec();
            reply.extend(send);
            relay.send_to(&reply, from).await.unwrap();
        }
    });
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert_eq!(
        lines.next_line().await.unwrap().as_deref(),
        Some("tunnels 1")
    );
    let proxy = aether::upstream::Upstream::parse(&format!("socks5://{inner}")).unwrap();
    let udp = proxy.associate().await.unwrap();
    let dst = "192.0.2.10:9999".parse().unwrap();
    for _ in 0..24 {
        udp.send_to(b"torbor-test", dst).await.unwrap();
        let mut response = [0; 32];
        let (n, origin) = udp.recv_from(&mut response).await.unwrap();
        assert_eq!(origin, dst);
        assert_eq!(&response[..n], b"torbor-test");
    }
    if chained {
        drop(control);
        assert!(!timeout(Duration::from_secs(2), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success());
        assert!(TcpListener::bind(inner).await.is_ok());
    } else {
        child.kill().await.unwrap();
    }
    peer.abort();
}
