#[path = "proton_agent.rs"]
mod agent;
// Dedicated sidecar mode for a user-exported WireGuard profile.
use crate::error::{AetherError, Result};
use crate::{aethernoize::AetherNoizeConfig, egress, netstack, socks, upstream, wireguard};
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    private: [u8; 32],
    public: [u8; 32],
    endpoint: SocketAddr,
    ipv4: Ipv4Addr,
    ipv6: Option<Ipv6Addr>,
    dns: Ipv4Addr,
    keepalive: u16,
    mtu: usize,
    agent: Option<agent::Credentials>,
}

// Each Proton process runs exactly one session.
pub(crate) static DNS: OnceLock<Ipv4Addr> = OnceLock::new();
pub(crate) static CARRIER_LOST: tokio::sync::Notify = tokio::sync::Notify::const_new();

fn loopback(value: &str) -> Result<SocketAddr> {
    value
        .parse::<SocketAddr>()
        .ok()
        .filter(|s| s.ip() == Ipv4Addr::LOCALHOST && s.port() != 0)
        .ok_or_else(|| AetherError::Other("Expected a local Duru VPN socket".into()))
}

pub(crate) async fn run(args: &[String]) -> Result<()> {
    let (listen, upstream) = match args {
        [listen] => (loopback(listen)?, None),
        [listen, proxy] => (loopback(listen)?, Some(loopback(proxy)?)),
        _ => return Err(AetherError::Other("Invalid Proton arguments".into())),
    };
    let profile: Profile = serde_json::from_reader(std::io::stdin().lock().take(65536))
        .map_err(|_| AetherError::Other("Invalid Proton profile".into()))?;
    egress::init()?;
    DNS.set(profile.dns)
        .map_err(|_| AetherError::Other("Proton already running".into()))?;
    tokio::select! {
        biased;
        _ = CARRIER_LOST.notified(), if upstream.is_some()=>Err(AetherError::Other("Proton UDP association closed".into())),
        result=serve(profile, listen, upstream)=>result,
    }
}

async fn serve(profile: Profile, listen: SocketAddr, upstream: Option<SocketAddr>) -> Result<()> {
    let off = AetherNoizeConfig::off();
    let verify = wireguard::verify_endpoint_keep_session(
        profile.endpoint,
        profile.private,
        profile.public,
        [0; 3],
        profile.ipv4,
        &off,
        Duration::from_secs(18),
        Some(profile.keepalive),
    );
    let (_, session) = if let Some(carrier) = upstream {
        let proxy = upstream::Upstream::parse(&format!("socks5://{carrier}"))?;
        upstream::through(proxy, verify).await?
    } else {
        verify.await?
    };
    let (out_tx, out_rx) = tokio::sync::mpsc::channel(crate::packet_queue_capacity());
    let (in_tx, in_rx) = tokio::sync::mpsc::channel(crate::packet_queue_capacity());
    let tunnel = wireguard::WgTunnel::from_established(session, Arc::new(off), in_tx, profile.ipv4);
    let mtu = profile.mtu.min(if upstream.is_some() {
        crate::INNER_MTU
    } else {
        crate::TUNNEL_MTU
    });
    let stack = netstack::spawn(
        &profile.ipv4.to_string(),
        &profile.ipv6.map(|ip| ip.to_string()).unwrap_or_default(),
        mtu,
        in_rx,
        out_tx,
    )?;
    let (permit, gate) = tokio::sync::oneshot::channel();
    let control = agent::run(stack.clone(), profile.agent, permit);
    let serve = async {
        tokio::time::timeout(Duration::from_secs(40), gate)
            .await
            .map_err(|_| AetherError::Other("Proton authorization timed out".into()))?
            .map_err(|_| AetherError::Other("Proton authorization stopped".into()))?;
        let listener = socks::bind_listener("socks5", listen, "--duru-vpn-proton").await?;
        println!("tunnels 1");
        socks::serve(listener, stack).await
    };
    tokio::select! {
        result = tunnel.run(out_rx) => result,
        result = control => result,
        result = serve => result,
    }
}
