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

pub(super) async fn apply_status(
    client: &reqwest::Client,
    cfg: &Config,
    session: &mut Session,
    directory: &mut Value,
) -> Result<()> {
    let Some(id) = directory["StatusID"].as_str() else {
        return Ok(());
    };
    if directory["LogicalServers"].as_array().is_some_and(|rows| {
        rows.iter()
            .all(|row| row["StatusReference"]["Index"].is_null() && row["Load"].is_number())
    }) {
        return Ok(());
    }
    ensure!(
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "Invalid directory status ID"
    );
    let path = format!("vpn/v2/status/{id}/binary");
    let request = |s: &Session| {
        api(client, s, &path, reqwest::Method::GET)
            .header("accept", "application/octet-stream")
            .send()
    };
    let mut response = request(session).await.map_err(|_| Unreachable)?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        refresh(client, cfg, session).await?;
        response = request(session).await.map_err(|_| Unreachable)?;
    }
    ensure!(
        response.status().is_success(),
        "Proton server status returned HTTP {}",
        response.status().as_u16()
    );
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Unreachable)? {
        ensure!(
            data.len() + chunk.len() <= LIMIT,
            "Oversized Proton status file"
        );
        data.extend_from_slice(&chunk);
    }
    merge(directory, &data)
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
    for logical in logicals.iter_mut().filter(|v| v.is_object()) {
        let row = logical["StatusReference"]["Index"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| i.checked_mul(6))
            .and_then(|offset| records.get(offset..)?.get(..6));
        let Some(row) = row else {
            logical["Status"] = json!(0);
            continue;
        };
        let flags = row[0];
        let partial = f32::from_le_bytes(row[2..].try_into()?);
        if flags & 3 != 3 || row[1] > 100 || !(0.0..=1.0).contains(&partial) {
            logical["Status"] = json!(0);
            continue;
        }
        logical["Load"] = json!(row[1]);
        logical["AutoEligible"] = json!(flags & 4 != 0);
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
}
