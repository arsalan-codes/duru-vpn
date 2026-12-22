//! Proton v2 links LogicalServers to a separate binary snapshot via StatusID.
//! Wire format: https://github.com/ProtonVPN/proton-vpn-binary-status/tree/c751e8cec075498096455a7e17e0802cdec1d6b4/src/status
use super::{Config, Session, api, refresh};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug)]
pub(super) struct Unreachable;
impl std::fmt::Display for Unreachable {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Proton directory transfer failed. Check the proxy connection.")
    }
}
impl std::error::Error for Unreachable {}

// Proton's Android client passes StatusID as an already encoded path value.
// Treat it as one opaque segment. Keep valid escapes intact (not %25XX),
// including escaped base64 padding, and never let it change the request URL.
fn status_path(id: &str) -> Option<String> {
    if id.is_empty() || id.len() > 4096 || !id.is_ascii() {
        return None;
    }
    let mut encoded = String::with_capacity(id.len());
    let mut bytes = id.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => {
                let hi = bytes.next()?;
                let lo = bytes.next()?;
                if !hi.is_ascii_hexdigit() || !lo.is_ascii_hexdigit() {
                    return None;
                }
                encoded.extend(['%', hi as char, lo as char]);
            }
            b'/' => encoded.push_str("%2F"),
            b if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b) => {
                encoded.push(b as char)
            }
            _ => return None,
        }
    }
    let decoded = percent_encoding::percent_decode_str(&encoded)
        .decode_utf8()
        .ok()?;
    if decoded.split('/').any(|part| matches!(part, "." | ".."))
        || decoded.contains(['\\', '%', '?', '#'])
        || decoded.chars().any(char::is_control)
    {
        return None;
    }
    Some(format!("vpn/v2/status/{encoded}/binary"))
}

pub(super) async fn apply_status(
    client: &reqwest::Client,
    cfg: &Config,
    session: &mut Session,
    directory: &mut Value,
) -> Result<()> {
    enrich(directory, |path| fetch(client, cfg, session, path)).await
}

// The signed-in directory contains the actual endpoints. A missing or
// outdated companion snapshot must not discard those validated endpoints.
async fn enrich<F, Fut>(directory: &mut Value, fetch: F) -> Result<()>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Result<Option<Vec<u8>>>>,
{
    let rows = directory["LogicalServers"]
        .as_array()
        .context("Missing Proton servers")?;
    ensure!(rows.len() <= 20_000, "Unexpected Proton server list");
    if !rows
        .iter()
        .any(|row| row["StatusReference"]["Index"].is_u64())
    {
        return Ok(());
    }
    let Some(path) = directory["StatusID"].as_str().and_then(status_path) else {
        tracing::warn!("Proton status reference unavailable, using directory entries");
        return Ok(());
    };
    if let Some(data) = fetch(path).await? {
        // merge validates the entire framing before writing any rows.
        if let Err(error) = merge(directory, &data) {
            tracing::warn!(%error, "Proton status snapshot unreadable, using directory entries");
        }
    }
    Ok(())
}

async fn fetch(
    client: &reqwest::Client,
    cfg: &Config,
    session: &mut Session,
    path: String,
) -> Result<Option<Vec<u8>>> {
    let request = |s: &Session| {
        api(client, s, &path, reqwest::Method::GET)
            .header("accept", "application/octet-stream")
            .timeout(std::time::Duration::from_secs(12))
            .send()
    };
    let mut result = request(session).await;
    if result
        .as_ref()
        .is_ok_and(|r| r.status() == reqwest::StatusCode::UNAUTHORIZED)
    {
        refresh(client, cfg, session).await?;
        result = request(session).await;
    }
    let Ok(mut response) = result else {
        // Never log a reqwest error here. It contains the opaque identifier.
        tracing::warn!("Proton status request failed, using directory entries");
        return Ok(None);
    };
    let code = response.status().as_u16();
    match code {
        200 => {}
        401 | 403 | 422 => {
            anyhow::bail!("Proton rejected the status request (HTTP {code}). Check your session.")
        }
        429 => anyhow::bail!("Proton rate limit reached. Wait before retrying."),
        _ => {
            tracing::warn!(code, "Proton status unavailable, using directory entries");
            return Ok(None);
        }
    }
    let mut data = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= LIMIT - data.len() => data.extend_from_slice(&chunk),
            Ok(None) => return Ok(Some(data)),
            _ => {
                tracing::warn!(
                    "Proton status transfer incomplete or oversized, using directory entries"
                );
                return Ok(None);
            }
        }
    }
}

fn merge(directory: &mut Value, data: &[u8]) -> Result<()> {
    let records = data
        .strip_prefix(&1u32.to_le_bytes())
        .context("Unsupported Proton status format")?;
    ensure!(
        !records.is_empty() && records.len().is_multiple_of(6),
        "Truncated Proton status file"
    );
    let logicals = directory
        .get_mut("LogicalServers")
        .and_then(Value::as_array_mut)
        .context("Missing Proton servers")?;
    ensure!(logicals.len() <= 20_000, "Unexpected Proton server list");
    // A snapshot with no matching records may be stale even if its length
    // is a multiple of the record size. It conveys no offline decisions.
    let count = (records.len() / 6) as u64;
    ensure!(
        logicals.iter().any(|row| row["StatusReference"]["Index"]
            .as_u64()
            .is_some_and(|i| i < count)),
        "Proton snapshot does not match the directory"
    );
    for logical in logicals.iter_mut().filter(|v| v.is_object()) {
        let Some(index) = logical["StatusReference"]["Index"].as_u64() else {
            // Inline and referenced entries may coexist in one directory.
            continue;
        };
        if index >= count {
            logical["Status"] = json!(0);
            continue;
        };
        let offset = index as usize * 6;
        let row = &records[offset..offset + 6];
        let flags = row[0];
        let partial = f32::from_le_bytes(row[2..].try_into()?);
        if flags & 3 != 3 || row[1] > 100 || !(0.0..=1.0).contains(&partial) {
            logical["Status"] = json!(0);
            continue;
        }
        logical["Load"] = json!(row[1]);
        logical["AutoEligible"] = json!(flags & 4 != 0 && logical["AutoEligible"] != false);
        logical["PartialScore"] = json!(partial);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn joins_by_index_and_rejects_bad_rows() {
        let mut dir = json!({"LogicalServers":[
            {"StatusReference":{"Index":1}},{"StatusReference":{"Index":0}},
            {"StatusReference":{"Index":2}},{"StatusReference":{"Index":3}},
            {"StatusReference":{"Index":u64::MAX}}
        ]});
        let data = [
            1, 0, 0, 0, 7, 53, 0, 0, 0, 0, 3, 25, 0, 0, 0, 63, 1, 42, 0, 0, 0, 0, 7, 13, 0, 0, 192,
            127,
        ];
        assert!(merge(&mut dir, &data[..9]).is_err());
        assert!(merge(&mut dir, &[3, 0, 0, 0]).is_err());
        merge(&mut dir, &data).unwrap();
        let rows = &dir["LogicalServers"];
        assert_eq!(rows[0]["Load"], 25);
        assert_eq!(rows[0]["AutoEligible"], false);
        assert_eq!(rows[1]["Load"], 53);
        assert_eq!(rows[1]["AutoEligible"], true);
        for i in 2..5 {
            assert_eq!(rows[i]["Status"], 0);
        }
    }

    #[test]
    fn opaque_ids_are_one_segment_and_not_double_encoded() {
        for token in [
            "2f93aaaa-ada2-4adb-b463-f4b32425e191",
            "abc:1.2~Z+Q==",
            "a%2Fb%3D",
            &"G".repeat(256),
        ] {
            let path = status_path(token).unwrap();
            let url = url::Url::parse(super::super::API)
                .unwrap()
                .join(&path)
                .unwrap();
            assert_eq!(url.host_str(), Some("vpn-api.proton.me"));
            assert_eq!(url.path(), format!("/vpn/v2/status/{token}/binary"));
            assert!(url.query().is_none() && url.fragment().is_none());
        }
        assert_eq!(
            status_path("ab/c==").unwrap(),
            "vpn/v2/status/ab%2Fc==/binary"
        );
        for bad in [
            "",
            " ",
            "..",
            "%2e.",
            "a/../b",
            "a%2F..%2Fb",
            "%252e%252e",
            "x%00",
            "x?y",
            "x#y",
            "a\\b",
            "s\n",
            "%zz",
            &"x".repeat(4097),
        ] {
            assert!(status_path(bad).is_none());
        }
    }

    fn logicals(id: Value) -> Value {
        let node = json!({"EntryIP":"89.187.185.161","Domain":"node.example","X25519PublicKey":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="});
        let row = |name: &str, tier| {
            json!({"Name":name,"ExitCountry":"US","Features":16,"Tier":tier,
            "Servers":[node],"StatusReference":{"Index":0}})
        };
        let mut offline = row("offline", 0);
        offline["Status"] = json!(0);
        json!({"StatusID":id,"LogicalServers":[row("US-FREE#94",0),row("paid",2),offline]})
    }

    #[tokio::test]
    async fn guest_refresh_keeps_valid_peers_if_snapshot_is_missing_or_invalid() {
        for id in [Value::Null, json!(""), json!("../bad"), json!({"v":1})] {
            let mut dir = logicals(id);
            enrich(&mut dir, |_| async { panic!("no status request expected") })
                .await
                .unwrap();
            let rows = super::super::available(&dir, 0, &json!([443]), &[]).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].name, "US-FREE#94");
            assert_eq!(rows[0].load, None);
        }
        for snapshot in [None, Some(vec![1, 0, 0, 0, 7]), Some(vec![99; 10])] {
            let mut dir = logicals(json!("v2.opaque+token=="));
            enrich(&mut dir, |path| async move {
                assert_eq!(path, "vpn/v2/status/v2.opaque+token==/binary");
                Ok(snapshot)
            })
            .await
            .unwrap();
            let rows = super::super::available(&dir, 0, &json!([443]), &[]).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].load, None);
        }
    }

    #[tokio::test]
    async fn mismatched_snapshot_cannot_mark_every_server_offline() {
        let mut dir = logicals(json!("v2"));
        for row in dir["LogicalServers"].as_array_mut().unwrap() {
            row["StatusReference"]["Index"] = json!(50);
        }
        let before = dir.clone();
        enrich(&mut dir, |_| async {
            Ok(Some(vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0]))
        })
        .await
        .unwrap();
        assert_eq!(dir, before);
    }

    #[tokio::test]
    async fn mixed_directory_keeps_inline_load_and_offline_and_manual_flags() {
        let mut dir = logicals(json!("a%2Fb%3D"));
        let mut inline = dir["LogicalServers"][0].clone();
        inline.as_object_mut().unwrap().remove("StatusReference");
        inline["Name"] = json!("inline");
        inline["Load"] = json!(30);
        dir["LogicalServers"].as_array_mut().unwrap().push(inline);
        enrich(&mut dir, |path| async move {
            assert_eq!(path, "vpn/v2/status/a%2Fb%3D/binary");
            Ok(Some(vec![1, 0, 0, 0, 3, 14, 0, 0, 0, 0]))
        })
        .await
        .unwrap();
        let rows = super::super::available(&dir, 0, &json!([443]), &[]).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].manual_only);
        assert_eq!(rows[0].load, Some(14));
        assert_eq!(rows[1].load, Some(30));
        dir["LogicalServers"] = json!([dir["LogicalServers"][3]]);
        enrich(&mut dir, |_| async { panic!("inline only") })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn authentication_errors_are_not_downgraded_to_missing_load() {
        let mut dir = logicals(json!("id"));
        let before = dir.clone();
        let err = enrich(&mut dir, |_| async { anyhow::bail!("session expired") })
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "session expired");
        assert_eq!(dir, before);
    }
}
