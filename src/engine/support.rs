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

/// Linux package for this distribution family, from /etc/os-release.
fn linux_package(version: &str, rev: u32) -> (String, &'static str) {
    let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    linux_package_for(&os_release, version, rev)
}

fn linux_package_for(os_release: &str, version: &str, rev: u32) -> (String, &'static str) {
    let field = |key: &str| {
        os_release.lines().find_map(|line| {
            line.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('='))
                .map(|value| value.trim_matches('"').to_ascii_lowercase())
        })
    };
    let family = format!(
        "{} {}",
        field("ID").unwrap_or_default(),
        field("ID_LIKE").unwrap_or_default()
    );
    if family.split_whitespace().any(|id| {
        matches!(id, "debian" | "ubuntu" | "linuxmint" | "pop" | "elementary")
    }) {
        (format!("duru-vpn_{version}-{rev}_amd64.deb"), "deb")
    } else if family.split_whitespace().any(|id| {
        matches!(
            id,
            "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "opensuse" | "suse"
        )
    }) {
        (format!("duru-vpn-{version}-{rev}.x86_64.rpm"), "rpm")
    } else {
        (
            format!("duru-vpn-{version}-{rev}-x86_64.pkg.tar.zst"),
            "arch",
        )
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

/// Exact-name Windows asset selection (no regex): the Setup.exe
/// installer wins over the portable ZIP when both are published, the
/// ZIP is only for pre-installer releases, and the pre-rebrand name is
/// the last resort. Pure so the real release asset list can be tested
/// on any host.
fn windows_asset(names: &[&str], version: &str, rev: u32) -> Option<(String, &'static str)> {
    let setup = format!("DuruVPN-{version}-Setup.exe");
    if names.contains(&setup.as_str()) {
        return Some((setup, "installer"));
    }
    let zip = format!("duru-vpn-{version}-{rev}-windows-x64.zip");
    if names.contains(&zip.as_str()) {
        return Some((zip, "zip"));
    }
    let legacy = format!("torbor-{version}-{rev}-windows-x64.zip");
    names.contains(&legacy.as_str()).then_some((legacy, "zip"))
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
    let assets = release["assets"]
        .as_array()
        .context("Release has no files")?;
    let names: Vec<&str> = assets.iter().filter_map(|a| a["name"].as_str()).collect();
    // Windows installs from the Setup.exe installer (the portable ZIP
    // cannot install itself); Linux picks the package for this distro.
    let (file, kind) = if cfg!(target_os = "android") {
        let file = format!("duru-vpn-{v}-{}.apk", android_abi(std::env::consts::ARCH));
        // The last pre-rebrand release may still be the latest stable build.
        if names.contains(&file.as_str()) {
            (file, "apk")
        } else {
            (file.replacen("duru-vpn-", "torbor-", 1), "apk")
        }
    } else if cfg!(windows) {
        windows_asset(&names, &v.to_string(), r).context("Platform download unavailable")?
    } else {
        let (file, kind) = linux_package(&v.to_string(), r);
        if names.contains(&file.as_str()) {
            (file, kind)
        } else {
            (file.replacen("duru-vpn-", "torbor-", 1), kind)
        }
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
        "kind": kind,
        "checksum_file": assets.iter().any(|a| a["name"] == format!("{file}.sha256")),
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
    download_controlled(tag, dir, &DownloadControl::new(), |_| {}).await
}

/// Returned (as the error message) when the user pauses; the partial
/// file and its state stay on disk so Resume continues with Range.
pub const DOWNLOAD_PAUSED: &str = "download-paused";
/// Returned when the user cancels; partial file and state are removed.
pub const DOWNLOAD_CANCELLED: &str = "download-cancelled";

/// Pause/cancel switch shared between the UI command and the download.
#[derive(Default)]
pub struct DownloadControl(std::sync::atomic::AtomicU8);

impl DownloadControl {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn reset(&self) {
        self.0.store(0, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn pause(&self) {
        self.0.store(1, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn cancel(&self) {
        self.0.store(2, std::sync::atomic::Ordering::SeqCst);
    }
    fn state(&self) -> u8 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[derive(Clone, Copy, Default)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
    pub speed_bps: u64,
    /// Bytes already on disk when this run started (0 = fresh start).
    pub resumed_from: u64,
    /// The server ignored Range/If-Range, so the download restarted
    /// from byte 0; the UI must say so honestly.
    pub restarted: bool,
}

fn part_path(dir: &Path, file: &str) -> PathBuf {
    dir.join(format!("{file}.part"))
}
fn state_path(dir: &Path, file: &str) -> PathBuf {
    dir.join(format!(".{file}.download.json"))
}

fn save_state(dir: &Path, state: &Value) {
    if let Some(file) = state["file"].as_str() {
        if let Ok(bytes) = serde_json::to_vec(state) {
            let _ = std::fs::write(state_path(dir, file), bytes);
        }
    }
}

/// A paused/interrupted download waiting on disk, for the UI to offer
/// Resume after an app restart. `None` when nothing is pending.
pub fn pending_download(dir: &Path) -> Option<Value> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with('.') && name.ends_with(".download.json")) {
            continue;
        }
        let state: Value = serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()?;
        let file = state["file"].as_str()?;
        let downloaded = std::fs::metadata(part_path(dir, file))
            .map(|m| m.len())
            .unwrap_or(0);
        return Some(json!({
            "tag": state["tag"],
            "file": file,
            "downloaded": downloaded,
            "total": state["total"].as_u64().unwrap_or(0),
        }));
    }
    None
}

/// Remove a pending partial download (the UI's Cancel after a restart).
pub fn discard_download(dir: &Path) {
    if let Some(pending) = pending_download(dir) {
        if let Some(file) = pending["file"].as_str() {
            let _ = std::fs::remove_file(part_path(dir, file));
            let _ = std::fs::remove_file(state_path(dir, file));
        }
    }
}

fn parse_sums(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == file && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

/// Start byte of a `Content-Range: bytes START-END/TOTAL` header.
fn content_range_start(value: &str) -> Option<u64> {
    value
        .strip_prefix("bytes ")?
        .split('-')
        .next()?
        .trim()
        .parse()
        .ok()
}

fn hash_prefix(path: &Path, hash: &mut Hash) -> Result<u64> {
    use std::io::Read;
    let mut fd = std::fs::File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    let mut len = 0u64;
    loop {
        let read = fd.read(&mut buf)?;
        if read == 0 {
            return Ok(len);
        }
        hash.update(&buf[..read]);
        len += read as u64;
    }
}

/// Download and verify the update asset, resuming a partial file with
/// HTTP Range + If-Range (ETag/Last-Modified) when the server allows
/// it. Pause and network drops keep the partial file; cancel removes
/// it. The finished file is verified against SHA256SUMS, the asset's
/// own `.sha256` file when published, and the GitHub release digest.
pub async fn download_controlled<F: FnMut(DownloadProgress)>(
    tag: &str,
    dir: &Path,
    control: &DownloadControl,
    mut progress: F,
) -> Result<PathBuf> {
    let release = latest().await?;
    ensure!(
        release["available"] == true && release["tag"] == tag,
        "Check for updates again"
    );
    let file = release["file"].as_str().context("Missing asset")?.to_owned();
    let repo = release["url"]
        .as_str()
        .and_then(|url| url.strip_suffix(&format!("/releases/tag/{tag}")))
        .context("Unexpected release URL")?;
    let base = format!("{}/releases/download/{tag}", repository_url(repo)?);
    // No total timeout: a 100+ MB asset on a slow link must not die at
    // 180 s. Connect and per-read stalls still time out.
    let c = download_client()?;
    let sums = c
        .get(format!("{base}/SHA256SUMS"))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let expected = parse_sums(&sums, &file).context("No checksum for this package")?;
    if let Some(digest) = release["digest"].as_str() {
        ensure!(
            digest == format!("sha256:{expected}"),
            "GitHub digest does not match release"
        );
    }
    if release["checksum_file"] == true {
        let own = c
            .get(format!("{base}/{file}.sha256"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        ensure!(
            parse_sums(&own, &file).as_deref() == Some(expected.as_str()),
            "Asset checksum file does not match SHA256SUMS"
        );
    }
    let total = release["size"].as_u64().unwrap_or(0);
    std::fs::create_dir_all(dir)?;
    let path = dir.join(&file);
    let part = part_path(dir, &file);
    // A previous attempt may already have downloaded and verified this
    // exact asset (e.g. the user then declined the installer UAC or
    // SmartScreen prompt). Re-verify the bytes on disk against the
    // freshly fetched checksum and reuse them instead of downloading
    // the whole installer again.
    if path.is_file() {
        let mut hash = Hash::new(&SHA256);
        if let Ok(len) = hash_prefix(&path, &mut hash) {
            let hex: String = hash
                .finish()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if hex == expected && (total == 0 || len == total) {
                progress(DownloadProgress {
                    downloaded: len,
                    total: total.max(len),
                    speed_bps: 0,
                    resumed_from: len,
                    restarted: false,
                });
                return Ok(path);
            }
        }
        let _ = std::fs::remove_file(&path);
    }

    // Reuse the partial file only when it belongs to this exact asset.
    let mut state: Value = std::fs::read(state_path(dir, &file))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|s: &Value| {
            s["tag"] == tag && s["file"] == file && s["expected"] == expected
        })
        .unwrap_or_else(|| {
            let _ = std::fs::remove_file(&part);
            json!({"tag": tag, "file": file, "total": total, "expected": expected})
        });
    state["total"] = json!(total);
    let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if total > 0 && have > total {
        let _ = std::fs::remove_file(&part);
        have = 0;
    }
    let resumed_from = have;
    let mut restarted = false;

    let mut attempt = 0;
    let (mut res, append) = loop {
        attempt += 1;
        ensure!(attempt <= 3, "Download could not be resumed");
        let mut request = c.get(format!("{base}/{file}"));
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
            if let Some(etag) = state["etag"].as_str() {
                request = request.header(reqwest::header::IF_RANGE, etag);
            } else if let Some(modified) = state["last_modified"].as_str() {
                request = request.header(reqwest::header::IF_RANGE, modified);
            }
        }
        let res = request.send().await?;
        match res.status().as_u16() {
            206 => {
                let start = res
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(content_range_start);
                if start == Some(have) {
                    break (res, true);
                }
                // Server resumed at the wrong offset: start over.
                let _ = std::fs::remove_file(&part);
                restarted = have > 0;
                have = 0;
            }
            200 => {
                restarted = have > 0;
                break (res, false);
            }
            416 if total > 0 && have == total => {
                // Already fully downloaded; verify what is on disk.
                break (res, true);
            }
            416 => {
                let _ = std::fs::remove_file(&part);
                restarted = have > 0;
                have = 0;
            }
            _ => {
                res.error_for_status()?;
                bail!("Unexpected download response");
            }
        }
    };
    if let Some(etag) = res
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
    {
        state["etag"] = json!(etag);
    }
    if let Some(modified) = res
        .headers()
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
    {
        state["last_modified"] = json!(modified);
    }
    save_state(dir, &state);

    let mut hash = Hash::new(&SHA256);
    let mut len = if append && have > 0 {
        hash_prefix(&part, &mut hash)?
    } else {
        0
    };
    let mut fd = crate::private_file()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&part)?;
    let started = std::time::Instant::now();
    let mut speed_bps = 0f64;
    let mut last_at = started;
    let mut last_len = len;
    progress(DownloadProgress {
        downloaded: len,
        total,
        speed_bps: 0,
        resumed_from,
        restarted,
    });
    let complete_on_disk = res.status().as_u16() == 416;
    if !complete_on_disk {
        loop {
            match control.state() {
                1 => {
                    fd.sync_all()?;
                    save_state(dir, &state);
                    bail!(DOWNLOAD_PAUSED);
                }
                2 => {
                    drop(fd);
                    let _ = std::fs::remove_file(&part);
                    let _ = std::fs::remove_file(state_path(dir, &file));
                    bail!(DOWNLOAD_CANCELLED);
                }
                _ => {}
            }
            let chunk = match res.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(err) => {
                    // Keep the partial file: Resume continues from here.
                    let _ = fd.sync_all();
                    save_state(dir, &state);
                    bail!(
                        "Download interrupted at {len} of {total} bytes ({err}). Resume to continue from where it stopped."
                    );
                }
            };
            len += chunk.len() as u64;
            ensure!(
                len <= 512 * 1024 * 1024 && (total == 0 || len <= total),
                "Package is larger than the release says"
            );
            fd.write_all(&chunk)?;
            hash.update(&chunk);
            let now = std::time::Instant::now();
            let elapsed = now.duration_since(last_at).as_secs_f64();
            if elapsed >= 0.25 {
                let instant = (len - last_len) as f64 / elapsed;
                speed_bps = if speed_bps == 0.0 {
                    instant
                } else {
                    speed_bps * 0.7 + instant * 0.3
                };
                last_at = now;
                last_len = len;
                progress(DownloadProgress {
                    downloaded: len,
                    total,
                    speed_bps: speed_bps as u64,
                    resumed_from,
                    restarted,
                });
            }
        }
    }
    if total > 0 && len < total {
        let _ = fd.sync_all();
        save_state(dir, &state);
        bail!(
            "Download interrupted at {len} of {total} bytes. Resume to continue from where it stopped."
        );
    }
    let hex: String = hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if hex != expected {
        drop(fd);
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(state_path(dir, &file));
        bail!("Corrupt update: checksum mismatch, partial file removed");
    }
    fd.sync_all()?;
    drop(fd);
    std::fs::rename(&part, &path)?;
    let _ = std::fs::remove_file(state_path(dir, &file));
    progress(DownloadProgress {
        downloaded: len,
        total: total.max(len),
        speed_bps: speed_bps as u64,
        resumed_from,
        restarted,
    });
    Ok(path)
}

/// Backwards-compatible wrapper used by older call sites.
pub async fn download_with_progress<F: FnMut(u64, u64)>(
    tag: &str,
    dir: &Path,
    mut progress: F,
) -> Result<PathBuf> {
    download_controlled(tag, dir, &DownloadControl::new(), |p| {
        progress(p.downloaded, p.total)
    })
    .await
}

fn download_client() -> Result<reqwest::Client> {
    super::install_crypto_provider();
    Ok(reqwest::Client::builder()
        .user_agent("DuruVPN")
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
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
        // Provider page from the user's own subscription headers:
        // https only, no embedded credentials.
        "subscription" => {
            let parsed = url::Url::parse(body).map_err(|_| anyhow::anyhow!("Invalid provider page"))?;
            ensure!(
                parsed.scheme() == "https"
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
                    && parsed.host_str().is_some(),
                "Invalid provider page"
            );
            project = parsed.to_string();
            &project
        }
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
    } else if cfg!(windows) {
        "1.0.0-1-windows-x64.zip"
    } else {
        // The test host's distro decides; legacy name keeps the suffix.
        return;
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

#[test]
fn linux_package_matches_distro_family() {
    assert_eq!(
        linux_package_for("ID=ubuntu\nID_LIKE=debian\n", "0.9.12", 1),
        ("duru-vpn_0.9.12-1_amd64.deb".into(), "deb")
    );
    assert_eq!(
        linux_package_for("ID=fedora\n", "0.9.12", 1).1,
        "rpm"
    );
    assert_eq!(
        linux_package_for("ID=arch\n", "0.9.12", 1).1,
        "arch"
    );
    assert_eq!(linux_package_for("", "0.9.12", 1).1, "arch");
}

#[test]
fn sums_and_content_range_parsing() {
    let hash = "a".repeat(64);
    let sums = format!("{hash}  duru-vpn-0.9.12-arm64-v8a.apk\n{} *other.zip\n", "b".repeat(64));
    assert_eq!(
        parse_sums(&sums, "duru-vpn-0.9.12-arm64-v8a.apk").as_deref(),
        Some(hash.as_str())
    );
    assert_eq!(parse_sums(&sums, "missing.apk"), None);
    assert_eq!(content_range_start("bytes 1024-2047/4096"), Some(1024));
    assert_eq!(content_range_start("bytes */4096"), None);
}

#[test]
fn pending_download_reports_partial_bytes() {
    let dir = std::env::temp_dir().join(format!("duru-pending-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert!(pending_download(&dir).is_none());
    std::fs::write(part_path(&dir, "f.apk"), vec![0u8; 123]).unwrap();
    save_state(
        &dir,
        &json!({"tag": "v0.9.12-1", "file": "f.apk", "total": 1000}),
    );
    let pending = pending_download(&dir).unwrap();
    assert_eq!(pending["downloaded"], 123);
    assert_eq!(pending["total"], 1000);
    discard_download(&dir);
    assert!(pending_download(&dir).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn windows_asset_selection_matches_real_v0915_release() {
    // The real v0.9.15-1 asset list (12 assets): Setup.exe + portable
    // ZIP, each with its own .sha256, SHA256SUMS, 4 APKs, Arch/deb/rpm.
    let names = [
        "DuruVPN-0.9.15-Setup.exe",
        "DuruVPN-0.9.15-Setup.exe.sha256",
        "duru-vpn-0.9.15-1-windows-x64.zip",
        "duru-vpn-0.9.15-1-windows-x64.zip.sha256",
        "SHA256SUMS",
        "duru-vpn-0.9.15-arm64-v8a.apk",
        "duru-vpn-0.9.15-armeabi-v7a.apk",
        "duru-vpn-0.9.15-x86_64.apk",
        "duru-vpn-0.9.15-universal.apk",
        "duru-vpn-0.9.15-1-x86_64.pkg.tar.zst",
        "duru-vpn_0.9.15-1_amd64.deb",
        "duru-vpn-0.9.15-1.x86_64.rpm",
    ];
    // Setup.exe wins over the ZIP even though both are published.
    assert_eq!(
        windows_asset(&names, "0.9.15", 1),
        Some(("DuruVPN-0.9.15-Setup.exe".into(), "installer"))
    );
    // A different version's installer must not match.
    assert_eq!(windows_asset(&names, "0.9.16", 1), None);
    // Pre-installer releases fall back to the portable ZIP, then legacy.
    let zip_only = ["duru-vpn-0.9.15-1-windows-x64.zip", "SHA256SUMS"];
    assert_eq!(windows_asset(&zip_only, "0.9.15", 1).unwrap().1, "zip");
    let legacy = ["torbor-0.9.15-1-windows-x64.zip", "SHA256SUMS"];
    assert_eq!(
        windows_asset(&legacy, "0.9.15", 1).unwrap().0,
        "torbor-0.9.15-1-windows-x64.zip"
    );
    // SHA256SUMS (9 entries) resolves the installer line exactly, not
    // the ZIP line or the installer's own .sha256 sidecar name.
    let setup_hash = "c".repeat(64);
    let sums = format!(
        "{setup_hash}  DuruVPN-0.9.15-Setup.exe\n{}  duru-vpn-0.9.15-1-windows-x64.zip\n",
        "d".repeat(64)
    );
    assert_eq!(
        parse_sums(&sums, "DuruVPN-0.9.15-Setup.exe").as_deref(),
        Some(setup_hash.as_str())
    );
}
