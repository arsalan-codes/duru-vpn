//! Optional Android virtual-DNS service routing. No listener is started for
//! standard VPN sessions. Only hostnames supplied by tun2proxy are eligible.
//! Never classify a shared IP as belonging to a service.
use ring::rand::{SecureRandom, SystemRandom};
use std::{collections::BTreeMap, io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};
use tun2proxy::{Args, CancellationToken, UserKey};

fn matches(host: &str, suffix: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        && host
            .strip_suffix(suffix)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))
}

struct Policy {
    engine: SocketAddr,
    domains: Vec<String>,
    password: String,
    blocked: CancellationToken,
}

impl Policy {
    fn direct(&self, host: &str, port: u16) -> bool {
        !self.blocked.is_cancelled()
            && matches!(port, 80 | 443)
            && self.domains.iter().any(|suffix| matches(host, suffix))
    }
}

pub async fn install(
    args: &mut Args,
    selected: &[String],
    blocked: CancellationToken,
) -> io::Result<()> {
    if selected.is_empty() || args.dns != tun2proxy::ArgDns::Virtual || blocked.is_cancelled() {
        return Ok(());
    }
    let catalog: BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("services.json"))?;
    let domains: Vec<_> = catalog
        .into_iter()
        .filter(|(name, _)| selected.contains(name))
        .flat_map(|(_, domains)| domains)
        .collect();
    if domains.is_empty() {
        return Ok(());
    }
    let engine: SocketAddr = args
        .proxy
        .addr
        .clone()
        .and_then(|addr| addr.try_into().ok())
        .ok_or_else(|| io::Error::other("Missing SOCKS endpoint"))?;
    if !engine.ip().is_loopback() || args.proxy.credentials.is_some() {
        return Err(io::Error::other(
            "Service routing requires the Android engine",
        ));
    }
    let mut secret = [0; 16];
    SystemRandom::new()
        .fill(&mut secret)
        .map_err(|_| io::Error::other("Session key unavailable"))?;
    let password = format!("{:032x}", u128::from_be_bytes(secret));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    args.proxy.addr = Some(listener.local_addr()?.into());
    args.proxy.credentials = Some(UserKey::new("duru", password.clone()));
    let policy = Arc::new(Policy {
        engine,
        domains,
        password,
        blocked,
    });
    let slots = Arc::new(Semaphore::new(args.max_sessions.max(1)));
    // This task and all streams belong to the dedicated TUN runtime.
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                continue;
            };
            let policy = policy.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let Ok(Ok((mut peer, direct))) =
                    timeout(Duration::from_secs(15), route(&mut client, &policy)).await
                else {
                    return;
                };
                tokio::select! {
                    _ = policy.blocked.cancelled(), if direct => {},
                    _ = copy_bidirectional(&mut client, &mut peer) => {},
                }
            });
        }
    });
    Ok(())
}

async fn field(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; usize::from(stream.read_u8().await?)];
    stream.read_exact(&mut bytes).await?;
    Ok(bytes)
}

async fn route(client: &mut TcpStream, policy: &Policy) -> io::Result<(TcpStream, bool)> {
    let invalid = || io::Error::other("Invalid local SOCKS request");
    if client.read_u8().await? != 5 || !field(client).await?.contains(&2) {
        return Err(invalid());
    }
    client.write_all(&[5, 2]).await?;
    if client.read_u8().await? != 1
        || field(client).await? != b"duru"
        || field(client).await? != policy.password.as_bytes()
    {
        return Err(invalid());
    }
    client.write_all(&[1, 0]).await?;
    let mut header = [0; 4];
    client.read_exact(&mut header).await?;
    if header[0] != 5 || !matches!(header[1], 1 | 3) || header[2] != 0 {
        return Err(invalid());
    }
    let mut frame = header.to_vec();
    let host = match header[3] {
        3 => {
            let name = field(client).await?;
            frame.push(name.len() as u8);
            frame.extend(&name);
            String::from_utf8(name).map_err(|_| invalid())?
        }
        1 | 4 => {
            frame.resize(if header[3] == 1 { 8 } else { 20 }, 0);
            client.read_exact(&mut frame[4..]).await?;
            String::new()
        }
        _ => return Err(invalid()),
    };
    let port = client.read_u16().await?;
    frame.extend(port.to_be_bytes());
    if header[1] == 1 && policy.direct(&host, port) {
        let peer = tokio::select! {
            _ = policy.blocked.cancelled() => return Err(invalid()),
            result = TcpStream::connect((host.as_str(), port)) => result?,
        };
        client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Ok((peer, true));
    }
    // Preserve IP, non-web, unmatched and UDP ASSOCIATE requests verbatim.
    // In particular, an engine error can never open a direct connection.
    let mut peer = TcpStream::connect(policy.engine).await?;
    peer.write_all(&[5, 1, 0]).await?;
    let mut hello = [0; 2];
    peer.read_exact(&mut hello).await?;
    if hello != [5, 0] {
        return Err(invalid());
    }
    peer.write_all(&frame).await?;
    Ok((peer, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn relay_authenticates_and_preserves_unmatched_requests() {
        use clap::Parser;
        let engine = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = format!("socks5://{}", engine.local_addr().unwrap());
        let mut args =
            Args::try_parse_from(["tun2proxy", "--proxy", &proxy, "--dns", "virtual"]).unwrap();
        install(
            &mut args,
            &["ChatGPT".to_string()],
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let addr = SocketAddr::try_from(args.proxy.addr.unwrap()).unwrap();
        let password = args.proxy.credentials.unwrap().password;
        timeout(Duration::from_secs(3), async {
            let mut denied = TcpStream::connect(addr).await.unwrap();
            denied.write_all(&[5, 1, 0]).await.unwrap();
            assert!(denied.read_u8().await.is_err());
            let mut client = TcpStream::connect(addr).await.unwrap();
            client.write_all(&[5, 2, 0, 2]).await.unwrap();
            assert_eq!(client.read_u16().await.unwrap(), 0x502);
            client.write_all(b"\x01\x04duru").await.unwrap();
            client.write_u8(password.len() as u8).await.unwrap();
            client.write_all(password.as_bytes()).await.unwrap();
            assert_eq!(client.read_u16().await.unwrap(), 0x100);
            let request = b"\x05\x01\x00\x03\x0bexample.org\x01\xbb";
            client.write_all(request).await.unwrap();
            let (mut upstream, _) = engine.accept().await.unwrap();
            let mut auth = [0; 3];
            upstream.read_exact(&mut auth).await.unwrap();
            assert_eq!(auth, [5, 1, 0]);
            upstream.write_all(&[5, 0]).await.unwrap();
            let mut forwarded = [0; 18];
            upstream.read_exact(&mut forwarded).await.unwrap();
            assert_eq!(&forwarded, request);
            upstream.write_all(b"reply").await.unwrap();
            let mut reply = [0; 5];
            client.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, b"reply");
        })
        .await
        .unwrap();
    }

    #[test]
    fn exact_domain_boundaries_and_lockdown() {
        let p = Policy {
            engine: "127.0.0.1:19050".parse().unwrap(),
            domains: vec!["chatgpt.com".into()],
            password: "test".into(),
            blocked: CancellationToken::new(),
        };
        assert!(p.direct("CHATGPT.com.", 443));
        assert!(p.direct("www.chatgpt.com", 80));
        for host in [
            "evilchatgpt.com",
            "chatgpt.com.evil",
            "chatgpt.com..",
            "1.1.1.1",
            "127.0.0.1:80.chatgpt.com",
        ] {
            assert!(!p.direct(host, 443));
        }
        assert!(!p.direct("chatgpt.com", 22));
        p.blocked.cancel();
        assert!(!p.direct("chatgpt.com", 443));
    }
}
