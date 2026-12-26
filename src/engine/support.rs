//! Update only from this project's published, stable release assets.
use anyhow::{Context, Result, bail, ensure};
use ring::digest::{Context as Hash, SHA256};
use semver::Version;
use serde_json::{Value, json};
use std::{
    io::Write,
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
        .user_agent("DuruVPN")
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
// GitHub keeps this ID across repository renames. Resolve web links only
// from this repository's metadata, never from a user-supplied download URL.
const REPOSITORY: &str = "https://api.github.com/repositories/1500838772";

/// Release APK suffix for the running Android architecture, so the update
/// notice and installer offer the build that matches the device.
fn android_abi(arch: &str) -> &'static str {
    match arch {
        "aarch64" => "arm64-v8a",
        "arm" => "armeabi-v7a",
        "x86_64" => "x86_64",
        _ => "universal",
    }
}

fn repository_url(url: &str) -> Result<&str> {
    let name = url
        .strip_prefix("https://github.com/arsalan-codes/")
        .context("Unexpected repository owner")?;
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "Invalid repository name"
    );
    Ok(url)
}

async fn latest() -> Result<Value> {
    let release: Value = client()?
        .get(format!("{REPOSITORY}/releases/latest"))
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    release_info(&release)
}

fn release_info(release: &Value) -> Result<Value> {
    ensure!(
        release["draft"] == false && release["prerelease"] == false,
        "Expected a published stable release"
    );
    let tag = release["tag_name"].as_str().context("Missing version")?;
    let (v, r) = parse(tag)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let rev = option_env!("PKGREL").unwrap_or("1").parse::<u32>()?;
    let file = if cfg!(target_os = "android") {
        format!("duru-vpn-{v}-{}.apk", android_abi(std::env::consts::ARCH))
    } else if cfg!(windows) {
        format!("duru-vpn-{v}-{r}-windows-x64.zip")
    } else {
        format!("duru-vpn-{v}-{r}-x86_64.pkg.tar.zst")
    };
    let assets = release["assets"]
        .as_array()
        .context("Release has no files")?;
    // The last pre-rebrand release may still be the latest stable build.
    let file = if assets.iter().any(|a| a["name"] == file) {
        file
    } else {
        file.replacen("duru-vpn-", "torbor-", 1)
    };
    let asset = assets
        .iter()
        .find(|a| a["name"] == file)
        .context("Platform download unavailable")?;
    ensure!(
        assets.iter().any(|a| a["name"] == "SHA256SUMS"),
        "Missing checksum"
    );
    let body = release["body"].as_str().unwrap_or_default();
    let current_tag = format!("v{current}-{rev}");
    let available = (v, r) > (current, rev);
    Ok(json!({
        "tag": tag,
        "available": available,
        "current": current_tag,
        "file": file,
        "digest": asset["digest"],
        "size": asset["size"].as_u64().unwrap_or(0),
        "name": release["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(tag),
        "url": release["html_url"],
        "published_at": release["published_at"],
        "notes": body,
    }))
}
/// Recent stable releases for the changelog timeline.
async fn releases(current_tag: &str) -> Result<Vec<Value>> {
    let list: Value = client()?
        .get(format!("{REPOSITORY}/releases?per_page=8"))
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let items = list.as_array().context("Release history missing")?;
    Ok(items
        .iter()
        .filter(|release| release["draft"] == false && release["prerelease"] == false)
        .take(8)
        .map(|release| {
            let tag = release["tag_name"].as_str().unwrap_or_default();
            json!({
                "tag": tag,
                "name": release["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(tag),
                "published_at": release["published_at"],
                "url": release["html_url"],
                "notes": release["body"].as_str().unwrap_or_default(),
                "current": tag == current_tag,
            })
        })
        .collect())
}
pub async fn check() -> Result<Value> {
    let mut info = latest()
        .await
        .map_err(|e| anyhow::anyhow!("Could not check GitHub for updates: {e}"))?;
    let current = info["current"].as_str().unwrap_or_default().to_owned();
    info["history"] = json!(releases(&current).await.unwrap_or_default());
    Ok(info)
}

pub async fn download(tag: &str, dir: &Path) -> Result<PathBuf> {
    download_with_progress(tag, dir, |_, _| {}).await
}

/// Download and verify the update asset. `progress` is called with
/// `(downloaded_bytes, total_bytes)` after every chunk; total is 0 when the
/// release does not publish an asset size.
pub async fn download_with_progress<F: FnMut(u64, u64)>(
    tag: &str,
    dir: &Path,
    mut progress: F,
) -> Result<PathBuf> {
    let release = latest().await?;
    ensure!(
        release["available"] == true && release["tag"] == tag,
        "Check for updates again"
    );
    let file = release["file"].as_str().context("Missing asset")?;
    let repo = release["url"]
        .as_str()
        .and_then(|url| url.strip_suffix(&format!("/releases/tag/{tag}")))
        .context("Unexpected release URL")?;
    let base = format!("{}/releases/download/{tag}", repository_url(repo)?);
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
    let total = match release["size"].as_u64().unwrap_or(0) {
        0 => res.content_length().unwrap_or(0),
        size => size,
    };
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file);
    let tmp = path.with_extension(format!("part.{}.{}", std::process::id(), super::unix_now()));
    let mut fd = crate::private_file()
        .create_new(true)
        .write(true)

        .open(&tmp)?;
    progress(0, total);
    let result = async {
        let mut hash = Hash::new(&SHA256);
        let mut len = 0u64;
        while let Some(chunk) = res.chunk().await? {
            len += chunk.len() as u64;
            ensure!(len <= 256 * 1024 * 1024, "Package exceeds 256 MiB");
            fd.write_all(&chunk)?;
            hash.update(&chunk);
            progress(len, total.max(len));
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

pub async fn page(page: &str, body: &str) -> Result<String> {
    if matches!(page, "feedback" | "release") {
        let repo: Value = client()?
            .get(REPOSITORY)
            .timeout(Duration::from_secs(12))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        return page_url(
            page,
            body,
            repo["html_url"]
                .as_str()
                .context("Missing repository URL")?,
        );
    }
    page_url(page, body, "")
}

fn page_url(page: &str, body: &str, repo: &str) -> Result<String> {
    let project;
    let mut url = url::Url::parse(match page {
        // Official download page: picks the right file for the visitor's
        // platform and architecture. Fixed URL, never user-supplied.
        "download" => "https://arsalan-codes.github.io/duru-vpn/",
        "account" => "https://account.proton.me/vpn/tv",
        "tokens" => "https://github.com/settings/personal-access-tokens/new",
        "profiles" => "https://account.protonvpn.com/downloads",
        "feedback" | "release" => {
            let path = if page == "feedback" {
                "issues/new"
            } else {
                "releases/latest"
            };
            project = format!("{}/{path}", repository_url(repo)?);
            &project
        }
        _ => bail!("Unknown page"),
    })?;
    if page == "feedback" {
        ensure!(body.chars().count() <= 1600, "Please shorten your report");
        url.query_pairs_mut()
            .append_pair("title", "Duru VPN app feedback")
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
        page_url(
            "feedback",
            "&token=123",
            "https://github.com/arsalan-codes/duru-vpn"
        )
        .unwrap()
        .ends_with("%26token%3D123")
    );
}

#[test]
fn update_accepts_previous_asset_names_and_prefers_duru() {
    let suffix = if cfg!(target_os = "android") {
        "1.0.0-arm64-v8a.apk"
    } else {
        "1.0.0-1-x86_64.pkg.tar.zst"
    };
    let legacy = format!("torbor-{suffix}");
    let modern = format!("duru-vpn-{suffix}");
    let mut r = json!({"draft":false,"prerelease":false,"tag_name":"v1.0.0-1","assets":[{"name":"SHA256SUMS"},{"name":legacy}]});
    assert_eq!(release_info(&r).unwrap()["file"], legacy);
    r["assets"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":modern}));
    assert_eq!(release_info(&r).unwrap()["file"], modern);
    r["assets"] = json!([{"name":"SHA256SUMS"},{"name":"unrelated.apk"}]);
    assert!(release_info(&r).is_err());
}

#[test]
fn repository_links_follow_renames_and_reject_untrusted_paths() {
    for name in ["duru-vpn", "torbor"] {
        let base = format!("https://github.com/arsalan-codes/{name}");
        assert_eq!(
            page_url("release", "", &base).unwrap(),
            format!("{base}/releases/latest")
        );
    }
    for url in [
        "https://github.com/other/duru-vpn",
        "https://github.com/arsalan-codes/../other",
        "https://github.com/arsalan-codes/repo?x",
    ] {
        assert!(repository_url(url).is_err());
    }
}

#[test]
fn download_page_is_the_fixed_official_url() {
    assert_eq!(
        page_url("download", "", "").unwrap(),
        "https://arsalan-codes.github.io/duru-vpn/"
    );
    assert!(page_url("download/../evil", "", "").is_err());
}

#[test]
fn android_update_asset_matches_device_architecture() {
    assert_eq!(android_abi("aarch64"), "arm64-v8a");
    assert_eq!(android_abi("arm"), "armeabi-v7a");
    assert_eq!(android_abi("x86_64"), "x86_64");
    assert_eq!(android_abi("riscv64"), "universal");
}
