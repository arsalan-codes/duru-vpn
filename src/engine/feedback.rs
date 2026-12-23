//! Opt-in public diagnostics. Neither log text nor free-form config fields are
//! serializable in a report. A token is only used for this project's issues.
use super::{psiphon::write_private, unix_now};
use crate::config::{AetherProtocol, BackendKind, Config};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::sync::Mutex;

static LOCK: Mutex<()> = Mutex::const_new(());
const API: &str = "https://api.github.com/repositories/1500838772/issues";
const USER_API: &str = "https://api.github.com/user";
const TITLE: &str = "Duru VPN automatic diagnostics";
fn issue_belongs_to(issue: &Value, login: &str) -> bool {
    matches!(
        issue["title"].as_str(),
        Some(TITLE | "Torbor automatic diagnostics")
    ) && issue["user"]["login"].as_str() == Some(login)
        && issue["pull_request"].is_null()
}
const CATEGORIES: [(&str, &[&str]); 12] = [
    ("Timeout", &["timeout", "timed out"]),
    (
        "DNS",
        &[
            "dns error",
            "dns fail",
            "resolve failed",
            "failed to resolve",
        ],
    ),
    ("Refused", &["refused"]),
    ("Permission", &["denied", "cap_net_admin"]),
    (
        "Network",
        &[
            "unreachable",
            "reset by peer",
            "network is down",
            "broken pipe",
        ],
    ),
    ("HTTP 403", &["403", "forbidden"]),
    (
        "TLS",
        &["tls error", "handshake failed", "certificate expired"],
    ),
    (
        "Authentication",
        &["unauthorized", "authentication failed", "401"],
    ),
    ("Crash", &["panic", "unexpectedly", "stopped during"]),
    ("Retry", &["retry", "reconnect"]),
    (
        "Connected",
        &["connected to", "bootstrap complete", "tunnel ready"],
    ),
    ("Other error", &["error", "failed", "failure"]),
];
#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
struct Report {
    engine: BackendKind,
    hops: Vec<BackendKind>,
    transport: Option<AetherProtocol>,
    winner: Option<BackendKind>,
    error: bool,
    counts: [u32; CATEGORIES.len()],
}
impl Report {
    fn collect(cfg: &Config, logs: &[String], error: Option<&str>, route: Option<&str>) -> Self {
        let engine = cfg.engine.backend;
        let hops = if engine == BackendKind::Chain {
            cfg.engine.chain.iter().take(8).copied().collect()
        } else {
            vec![]
        };
        let transport = (engine == BackendKind::Aether || hops.contains(&BackendKind::Aether))
            .then_some(cfg.engine.aether_protocol);
        let winner = route.and_then(|s| {
            [
                BackendKind::Tor,
                BackendKind::Aether,
                BackendKind::Subscription,
                BackendKind::Xray,
                BackendKind::SingBox,
                BackendKind::Psiphon,
                BackendKind::Proton,
            ]
            .into_iter()
            .find(|k| s == k.as_str() || (*k == BackendKind::Aether && s.starts_with("aether-")))
        });
        let mut counts = [0; CATEGORIES.len()];
        for line in logs.iter().map(String::as_str).chain(error) {
            let lower = line.to_ascii_lowercase();
            if let Some(i) = CATEGORIES
                .iter()
                .position(|(_, terms)| terms.iter().any(|term| lower.contains(term)))
            {
                counts[i] += 1
            }
        }
        Self {
            engine,
            hops,
            transport,
            winner,
            error: error.is_some(),
            counts,
        }
    }
    fn render(&self) -> String {
        let mut text = self.engine.as_str().to_string();
        for k in &self.hops {
            text.push_str(" → ");
            text.push_str(k.as_str());
        }
        if let Some(k) = self.transport {
            text.push(' ');
            text.push_str(k.as_str())
        }
        if let Some(k) = self.winner {
            text.push_str(" via ");
            text.push_str(k.as_str())
        }
        if self.error {
            text.push_str(" · engine error")
        }
        for ((name, _), n) in CATEGORIES.iter().zip(self.counts) {
            if n > 0 {
                text.push_str(&format!("\n- {name} {n}"))
            }
        }
        text
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Preferences {
    token: String,
    issue: Option<u64>,
    reports: Vec<Report>,
    pending: bool,
    next: u64,
    failures: u32,
}
impl Preferences {
    fn remember(&mut self, report: Report) {
        if self.reports.last() == Some(&report) {
            return;
        }
        self.reports.push(report);
        if self.reports.len() > 8 {
            self.reports.remove(0);
        }
        self.pending = true;
    }
    fn body(&self) -> String {
        let rows = self
            .reports
            .iter()
            .map(Report::render)
            .collect::<Vec<_>>()
            .join("\n\n");
        format!(
            "Duru VPN {} · {}\n\nRecent route snapshots, oldest first. Counts use overlapping local log windows.\n\n{rows}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        )
    }
    async fn upload(&self) -> Result<u64> {
        super::install_crypto_provider();
        let client = reqwest::Client::builder()
            .user_agent("DuruVPN")
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(12))
            .build()?;
        let request = if let Some(id) = self.issue {
            // The issue number is stored locally, so verify the target is still
            // the token owner's own diagnostics issue before editing it.
            let me = client.get(USER_API).bearer_auth(&self.token).send().await?;
            ensure!(me.status().is_success(), "GitHub declined the report");
            let me: Value = me.json().await?;
            let login = me["login"].as_str().context("Missing account login")?;
            let existing = client
                .get(format!("{API}/{id}"))
                .bearer_auth(&self.token)
                .send()
                .await?;
            ensure!(existing.status().is_success(), "GitHub declined the report");
            let existing: Value = existing.json().await?;
            ensure!(
                issue_belongs_to(&existing, login),
                "Refusing to edit an unexpected issue"
            );
            client
                .patch(format!("{API}/{id}"))
                .json(&json!({"body":self.body()}))
        } else {
            client
                .post(API)
                .json(&json!({"title":TITLE,"body":self.body()}))
        };
        let res = request.bearer_auth(&self.token).send().await?;
        ensure!(res.status().is_success(), "GitHub declined the report");
        let payload: Value = res.json().await?;
        let number = payload["number"].as_u64().context("Missing issue number")?;
        if let Some(id) = self.issue {
            ensure!(number == id, "GitHub updated an unexpected issue");
        }
        Ok(number)
    }
}
pub async fn manage(
    dir: &Path,
    cfg: &Config,
    action: &str,
    token: String,
    logs: &[String],
    error: Option<&str>,
    route: Option<&str>,
) -> Result<Value> {
    let _guard = LOCK.lock().await;
    let path = dir.join("github-feedback.json");
    if action == "disable" && path.try_exists()? {
        std::fs::remove_file(&path)?;
    }
    let mut p: Preferences = if path.try_exists()? {
        serde_json::from_slice(&std::fs::read(&path)?)?
    } else {
        Preferences::default()
    };
    let report = Report::collect(cfg, logs, error, route);
    let preview = report.render();
    match action {
        "enable" => {
            ensure!(p.token.is_empty(), "Disable first to change account");
            let t = token.trim();
            ensure!(
                (t.starts_with("github_pat_") || t.starts_with("ghp_"))
                    && (30..=256).contains(&t.len())
                    && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "Enter a GitHub access token with issue access"
            );
            std::fs::create_dir_all(dir)?;
            p.token = t.to_owned();
            write_private(&path, &serde_json::to_vec(&p)?)?;
        }
        "status" | "disable" | "tick" => {}
        _ => bail!("Unknown feedback action"),
    }
    if action == "tick" && !p.token.is_empty() {
        let now = unix_now();
        let changed = p.reports.last() != Some(&report);
        p.remember(report);
        if p.pending && now >= p.next {
            // Persist a cooldown before a potentially ambiguous network timeout.
            p.next = now + 300;
            write_private(&path, &serde_json::to_vec(&p)?)?;
            match p.upload().await {
                Ok(id) => {
                    p.issue = Some(id);
                    p.pending = false;
                    p.failures = 0;
                }
                Err(_) => {
                    p.failures = p.failures.saturating_add(1);
                    p.next = now + 300 * (1 << p.failures.min(6));
                }
            }
            write_private(&path, &serde_json::to_vec(&p)?)?;
        } else if changed {
            write_private(&path, &serde_json::to_vec(&p)?)?;
        }
    }
    Ok(
        json!({"enabled":!p.token.is_empty(),"issue":p.issue,"pending":p.pending,"failed":p.failures>0,"preview":preview}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_free_text_or_token_in_bundles() {
        let mut p = Preferences {
            token: "ghp_PRIVATE".into(),
            ..Default::default()
        };
        let logs = vec![
            "timeout at 192.0.2.3 https://user:pass@secret.org".to_string(),
            "DNS failed key=secret".into(),
        ];
        let r = Report::collect(
            &Config::default(),
            &logs,
            Some("403 secret"),
            Some("secret"),
        );
        p.remember(r.clone());
        p.remember(r);
        assert_eq!(p.reports.len(), 1);
        for forbidden in ["secret", "192.0", "ghp_", "user", "pass"] {
            assert!(!p.body().contains(forbidden));
        }
        assert!(
            p.body().contains("Timeout 1")
                && p.body().contains("HTTP 403 1")
                && p.body().contains("DNS 1")
        );
    }
    #[test]
    fn only_own_diagnostics_issues_are_edited() {
        let issue = json!({"title": TITLE, "user": {"login": "alice"}});
        assert!(issue_belongs_to(&issue, "alice"));
        let previous = json!({"title":"Torbor automatic diagnostics","user":{"login":"alice"}});
        assert!(issue_belongs_to(&previous, "alice"));
        assert!(!issue_belongs_to(&previous, "mallory"));
        assert!(!issue_belongs_to(&issue, "mallory"));
        assert!(!issue_belongs_to(
            &json!({"title": "Another issue", "user": {"login": "alice"}}),
            "alice"
        ));
        assert!(!issue_belongs_to(
            &json!({"title": TITLE, "user": {"login": "alice"}, "pull_request": {}}),
            "alice"
        ));
    }

    #[tokio::test]
    async fn no_opt_in_no_storage_or_upload() {
        let dir = std::env::temp_dir().join(format!("duru-vpn-feedback-{}", std::process::id()));
        let cfg = Config::default();
        let tick = manage(&dir, &cfg, "tick", String::new(), &[], None, None)
            .await
            .unwrap();
        assert_eq!(tick["enabled"], false);
        assert!(!dir.exists());
        let token = format!("github_pat_{}", "x".repeat(32));
        let enabled = manage(&dir, &cfg, "enable", token.clone(), &[], None, None)
            .await
            .unwrap();
        assert!(!enabled.to_string().contains(&token));
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join("github-feedback.json");
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        manage(&dir, &cfg, "disable", String::new(), &[], None, None)
            .await
            .unwrap();
        assert!(!file.exists());
        std::fs::remove_dir(dir).unwrap();
    }
}
