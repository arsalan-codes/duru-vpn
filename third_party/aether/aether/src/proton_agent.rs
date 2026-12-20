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
fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
/// Agent reason codes that end the session. 86104 is the transitional
/// restricted/bouncing state: it keeps waiting for a matching connected
/// status instead of failing (usque-app `reason_status`).
fn fatal_reason(reason: &Value, has_final: bool) -> Result<bool> {
    let object = reason.as_object().ok_or_else(denied)?;
    let code = object
        .get("code")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(denied)?;
    let final_error = match object.get("final") {
        None => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(denied()),
    };
    if code == 86104 {
        return Ok(false);
    }
    Ok(code == 0
        || matches!(code, 86100..=86106 | 86110..=86115 | 86120..=86122 | 86150..=86154)
        || (has_final && final_error))
}
/// True when connected, false while waiting/jailed/restricted; Err on fatal
/// status frames or malformed responses (usque-app `status`).
fn connected(v: &Value) -> Result<bool> {
    let object = v.as_object().ok_or_else(denied)?;
    if let Some(error) = object.get("error").filter(|v| !v.is_null()) {
        return if fatal_reason(error, false)? {
            Err(denied())
        } else {
            Ok(false)
        };
    }
    let status = object
        .get("status")
        .and_then(Value::as_object)
        .ok_or_else(denied)?;
    if let Some(reason) = status.get("reason").filter(|v| !v.is_null()) {
        return if fatal_reason(reason, true)? {
            Err(denied())
        } else {
            Ok(false)
        };
    }
    match status.get("state").and_then(Value::as_str) {
        Some("connected") => Ok(true),
        Some("jailed") => Ok(false),
        Some("hard-jailed") => Err(denied()),
        _ => Err(denied()),
    }
}
/// Preference echoes are independent of the authenticated state: a missing
/// echo does not kill an established session, while an explicit jail or a
/// mismatched bouncing label still closes the gate (usque-app
/// `authorization_features`).
fn authorized(v: &Value, label: Option<&str>) -> Result<bool> {
    let received = match &v["status"]["features"] {
        Value::Null => return Ok(label.is_none()),
        Value::Object(received) => received,
        _ => return Err(denied()),
    };
    match received.get("jail") {
        None | Some(Value::Bool(false)) => {}
        Some(Value::Bool(true)) => return Ok(false),
        _ => return Err(denied()),
    }
    let Some(expected) = label else {
        return Ok(true);
    };
    match received.get("bouncing") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(actual)) if valid_label(actual) => Ok(actual == expected),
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
    let mut authenticated = false;
    let mut ready = Some(ready);
    let mut authorization_deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    let mut beat = tokio::time::interval(Duration::from_secs(30));
    beat.tick().await;
    loop {
        // While authorized a missed response is a transport failure; while
        // waiting or re-authorizing the grace deadline bounds the wait.
        let window = if authenticated {
            Duration::from_secs(42)
        } else {
            authorization_deadline.saturating_duration_since(tokio::time::Instant::now())
        };
        if window.is_zero() {
            return Err(denied());
        }
        let read = timeout(window, receive(&mut reader));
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
        let is_connected = connected(&value)?;
        let allowed = if is_connected {
            authorized(&value, credentials.label.as_deref())?
        } else {
            false
        };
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
            authenticated = true;
            if let Some(sender) = ready.take() {
                sender.send(()).map_err(|_| denied())?;
            }
        } else if authenticated {
            // A transient jail, restricted status (86104) or a preference
            // echo that clears bouncing closes the gate instead of ending the
            // session; re-authorization gets a 35 second grace window, as in
            // usque-app `protocol_loop_with_label`.
            authenticated = false;
            authorization_deadline = tokio::time::Instant::now() + Duration::from_secs(35);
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
        // Jailed and restricted states are not connected, but not fatal.
        assert!(!connected(&json!({"status":{"state":"jailed"}})).unwrap());
        assert!(!connected(
            &json!({"status":{"state":"hard-jailed","reason":{"code":86104,"final":false}}})
        )
        .unwrap());
        assert!(!connected(&json!({"error":{"code":99000}})).unwrap());
        let status = json!({"status":{"state":"connected","features":{"bouncing":"L1"}}});
        assert!(connected(&status).unwrap());
        assert!(!authorized(&status, Some("L2")).unwrap());
        assert!(authorized(&status, Some("L1")).unwrap());
        assert!(authorized(&status, None).unwrap());
        // Missing preference echoes do not invalidate connected, but an
        // explicit jail or mismatched bouncing does.
        assert!(authorized(
            &json!({"status":{"state":"connected","features":null}}),
            None
        )
        .unwrap());
        assert!(!authorized(
            &json!({"status":{"state":"connected","features":{"bouncing":"L1"}}}),
            Some("L2")
        )
        .unwrap());
        assert!(!authorized(
            &json!({"status":{"state":"connected","features":{"jail":true}}}),
            None
        )
        .unwrap());
        // Fatal agent errors and malformed frames fail closed.
        assert!(connected(&json!({"error":{"code":86100}})).is_err());
        assert!(
            connected(&json!({"status":{"state":"hard-jailed","reason":{"code":86102}}})).is_err()
        );
        assert!(connected(
            &json!({"status":{"state":"hard-jailed","reason":{"code":99000,"final":true}}})
        )
        .is_err());
        assert!(connected(&json!({})).is_err());
        assert!(authorized(
            &json!({"status":{"state":"connected","features":{"jail":"true"}}}),
            None
        )
        .is_err());
    }
}
