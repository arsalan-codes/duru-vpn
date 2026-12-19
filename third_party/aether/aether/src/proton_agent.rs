//! Proton's authenticated control flow lives exclusively inside the WireGuard stack.
//! Reference: ProtonVPN/local-agent-rs and GeorgeXie2333/usque-app f0358c56.
//! proton-ca.pem is the pair of public VPN roots from the latter's vpn_ca.pem.
use crate::{
    error::{AetherError, Result},
    netstack::StackHandle,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::oneshot,
    time::timeout,
};
use tokio_rustls::{
    rustls::{
        self,
        pki_types::{pem::PemObject, CertificateDer, PrivatePkcs8KeyDer, ServerName},
    },
    TlsConnector,
};

#[derive(serde::Deserialize)]
pub(crate) struct Credentials {
    domain: String,
    label: Option<String>,
    key: String,
    certificate: String,
    expires: u64,
}

fn denied() -> AetherError {
    AetherError::Other("Proton VPN agent did not authorize this session".into())
}
fn authorized(v: &Value, label: Option<&str>) -> Result<bool> {
    let status = &v["status"];
    if !v["error"].is_null() || !status["reason"].is_null() {
        return Err(denied());
    }
    match status["state"].as_str() {
        Some("connected") => {
            let f = &status["features"];
            if !f["jail"].is_null() && f["jail"] != false {
                return Err(denied());
            }
            Ok(f["bouncing"].as_str().filter(|s| !s.is_empty()) == label)
        }
        Some("jailed") => Ok(false),
        _ => Err(denied()),
    }
}
async fn send(w: &mut (impl AsyncWrite + Unpin), v: Value) -> Result<()> {
    let bytes = serde_json::to_vec(&v).map_err(|_| denied())?;
    w.write_u32(bytes.len() as u32).await?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}
async fn receive(r: &mut (impl AsyncRead + Unpin)) -> Result<Value> {
    let n = r.read_u32().await? as usize;
    if !(1..=32768).contains(&n) {
        return Err(denied());
    }
    let mut bytes = vec![0; n];
    r.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(|_| denied())
}

async fn control(
    stream: tokio::io::DuplexStream,
    credentials: Credentials,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(include_bytes!("proton-ca.pem")) {
        roots
            .add(cert.map_err(|_| denied())?)
            .map_err(|_| denied())?;
    }
    let chain = CertificateDer::pem_slice_iter(credentials.certificate.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| denied())?;
    let key = PrivatePkcs8KeyDer::from(STANDARD.decode(&credentials.key).map_err(|_| denied())?);
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| denied())?
    .with_root_certificates(roots)
    .with_client_auth_cert(chain, key.into())
    .map_err(|_| denied())?;
    let name = ServerName::try_from(credentials.domain).map_err(|_| denied())?;
    if !matches!(name, ServerName::DnsName(_)) {
        return Err(denied());
    }
    let tls = TlsConnector::from(Arc::new(tls))
        .connect(name, stream)
        .await
        .map_err(|_| denied())?;
    let (mut reader, mut writer) = tokio::io::split(tls);
    let status = json!({"status-get":{"features-statistics":false}});
    send(&mut writer, status.clone()).await?;
    let mut first = true;
    let mut ready = Some(ready);
    let mut beat = tokio::time::interval(Duration::from_secs(30));
    beat.tick().await;
    loop {
        let read = timeout(Duration::from_secs(42), receive(&mut reader));
        tokio::pin!(read);
        let value = loop {
            tokio::select! {
            response=&mut read=>break response.map_err(|_|denied())??,
            _=beat.tick()=>timeout(Duration::from_secs(6),send(&mut writer,status.clone())).await.map_err(|_|denied())??,
            }
        };
        if SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| denied())?
            .as_secs()
            >= credentials.expires
        {
            return Err(denied());
        }
        let allowed = authorized(&value, credentials.label.as_deref())?;
        if first {
            first = false;
            let mut prefs = json!({"netshield-level":0,"randomized-nat":false,"split-tcp":false});
            if let Some(label) = &credentials.label {
                prefs["bouncing"] = json!(label);
            }
            send(&mut writer, json!({"features-set":prefs})).await?;
            send(&mut writer, status.clone()).await?;
        }
        if allowed {
            if let Some(sender) = ready.take() {
                sender.send(()).map_err(|_| denied())?;
            }
        } else if ready.is_none() {
            return Err(denied());
        }
    }
}

pub(crate) async fn run(
    stack: StackHandle,
    credentials: Option<Credentials>,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let Some(credentials) = credentials else {
        ready.send(()).map_err(|_| denied())?;
        return std::future::pending().await;
    };
    let conn = stack.open_tcp(([10, 2, 0, 1], 65432).into()).await?;
    let (tx, mut rx) = conn.into_split();
    let (stream, pipe) = tokio::io::duplex(65536);
    let (mut r, mut w) = tokio::io::split(pipe);
    let uplink = async {
        let mut b = [0; 8192];
        loop {
            let n = r.read(&mut b).await?;
            if n == 0 {
                return Err(denied());
            }
            tx.send(b[..n].to_vec()).await?;
        }
    };
    let downlink = async {
        while let Some(bytes) = rx.recv().await {
            w.write_all(&bytes).await?;
        }
        Err(denied())
    };
    tokio::select! {
    r=control(stream,credentials,ready)=>r,
    r=uplink=>r,
    r=downlink=>r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_traffic_until_authorized() {
        assert!(!authorized(&json!({"status":{"state":"jailed"}}), None).unwrap());
        let status = json!({"status":{"state":"connected","features":{"bouncing":"L1"}}});
        assert!(!authorized(&status, Some("L2")).unwrap());
        assert!(authorized(&status, Some("L1")).unwrap());
        assert!(authorized(
            &json!({"status":{"state":"connected","features":{"jail":true}}}),
            None
        )
        .is_err());
        assert!(authorized(&json!({"error":{"code":3}}), None).is_err());
    }
}
