//! Update only from this project's published, stable release assets.
use anyhow::{Context, Result, bail, ensure};
use ring::digest::{Context as Hash, SHA256};
use semver::Version;
use serde_json::{Value, json};
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

fn parse(tag: &str) -> Result<(Version, u32)> {
    let (v, r) = tag
        .strip_prefix('v')
        .and_then(|s| s.split_once('-'))
        .context("Expected stable release")?;
    let v = Version::parse(v)?;
    let r = r.parse::<u32>()?;
    ensure!(
        v.pre.is_empty() && v.build.is_empty() && r > 0 && format!("v{v}-{r}") == tag,
        "Invalid release"
    );
    Ok((v, r))
}
fn client() -> Result<reqwest::Client> {
    super::install_crypto_provider();
    Ok(reqwest::Client::builder()
        .user_agent("Torbor")
        .https_only(true)
        .timeout(Duration::from_secs(180))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() < 5
                && a.url().scheme() == "https"
                && matches!(
                    a.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .build()?)
}
async fn latest() -> Result<Value> {
    let release: Value = client()?
        .get("https://api.github.com/repos/arsalan-codes/torbor/releases/latest")
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(
        release["draft"] == false && release["prerelease"] == false,
        "Expected a published stable release"
    );
    let tag = release["tag_name"].as_str().context("Missing version")?;
    let (v, r) = parse(tag)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let rev = option_env!("PKGREL").unwrap_or("1").parse::<u32>()?;
    let file = if cfg!(target_os = "android") {
        format!("torbor-{v}-arm64-v8a.apk")
    } else {
        format!("torbor-{v}-{r}-x86_64.pkg.tar.zst")
    };
    let assets = release["assets"]
        .as_array()
        .context("Release has no files")?;
    let asset = assets
        .iter()
        .find(|a| a["name"] == file)
        .context("Platform download unavailable")?;
    ensure!(
        assets.iter().any(|a| a["name"] == "SHA256SUMS"),
        "Missing checksum"
    );
    Ok(json!({"tag":tag,"available":(v,r)>(current,rev),"file":file,"digest":asset["digest"]}))
}
pub async fn check() -> Result<Value> {
    latest()
        .await
        .map_err(|e| anyhow::anyhow!("Could not check GitHub for updates: {e}"))
}

pub async fn download(tag: &str, dir: &Path) -> Result<PathBuf> {
    let release = latest().await?;
    ensure!(
        release["available"] == true && release["tag"] == tag,
        "Check for updates again"
    );
    let file = release["file"].as_str().context("Missing asset")?;
    let base = format!("https://github.com/arsalan-codes/torbor/releases/download/{tag}");
    let c = client()?;
    let sums = c
        .get(format!("{base}/SHA256SUMS"))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let expected = sums
        .lines()
        .filter_map(|s| s.split_once("  "))
        .find(|(_, name)| *name == file)
        .map(|p| p.0)
        .context("No checksum for this package")?;
    ensure!(
        release["digest"] == format!("sha256:{expected}"),
        "GitHub digest does not match release"
    );
    let mut res = c
        .get(format!("{base}/{file}"))
        .send()
        .await?
        .error_for_status()?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file);
    let tmp = path.with_extension(format!("part.{}.{}", std::process::id(), super::unix_now()));
    let mut fd = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = async {
        let mut hash = Hash::new(&SHA256);
        let mut len = 0;
        while let Some(chunk) = res.chunk().await? {
            len += chunk.len();
            ensure!(len <= 256 * 1024 * 1024, "Package exceeds 256 MiB");
            fd.write_all(&chunk)?;
            hash.update(&chunk);
        }
        let hex: String = hash
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        ensure!(hex == expected, "Corrupt update");
        fd.sync_all()?;
        std::fs::rename(&tmp, &path)?;
        Ok(path)
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

pub fn page(page: &str, body: &str) -> Result<String> {
    let mut url = url::Url::parse(match page {
        "account" => "https://account.proton.me/vpn/tv",
        "tokens" => "https://github.com/settings/personal-access-tokens/new",
        "profiles" => "https://account.protonvpn.com/downloads",
        "feedback" => "https://github.com/arsalan-codes/torbor/issues/new",
        "release" => "https://github.com/arsalan-codes/torbor/releases/latest",
        _ => bail!("Unknown page"),
    })?;
    if page == "feedback" {
        ensure!(body.chars().count() <= 1600, "Please shorten your report");
        url.query_pairs_mut()
            .append_pair("title", "Torbor app feedback")
            .append_pair("body", body);
    }
    Ok(url.to_string())
}
#[test]
fn rejects_unsafe_tags_and_encodes_drafts() {
    for bad in [
        "v0.6.1-beta.1",
        "v0.6.1-1/../bad",
        "v0.6.0-0",
        "v0.6.0+build-2",
        "v0.6.0-01",
    ] {
        assert!(parse(bad).is_err());
    }
    assert!(parse("v0.6.0-10").unwrap() > parse("v0.6.0-2").unwrap());
    assert!(
        page("feedback", "&token=123")
            .unwrap()
            .ends_with("%26token%3D123")
    );
}
