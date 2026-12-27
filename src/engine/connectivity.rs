//! Own the user's connect intent independently of a particular engine attempt.
//! Explicit shutdown wins over link changes, including while waiting for a retry.
use super::{status, tun, unix_now};
use crate::config::Config;
use anyhow::Result;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{
    sync::{oneshot, watch},
    time::sleep,
};

#[cfg(target_os = "android")]
static LINK: std::sync::LazyLock<watch::Sender<bool>> =
    std::sync::LazyLock::new(|| watch::channel(true).0);

#[cfg(target_os = "android")]
pub fn set_online(online: bool) {
    LINK.send_if_modified(|old| {
        let changed = *old != online;
        *old = online;
        changed
    });
}

#[cfg(target_os = "linux")]
fn has_route(v4: &str, v6: &str, tunnel: &str, carrier: impl Fn(&str) -> bool) -> bool {
    let usable = |name: &str| name != "lo" && name != tunnel && carrier(name);
    v4.lines().skip(1).any(|line| {
        let f: Vec<_> = line.split_whitespace().collect();
        f.len() >= 8
            && f[1] == "00000000"
            && f[7] == "00000000"
            && u32::from_str_radix(f[3], 16).is_ok_and(|flags| flags & 0x201 == 1)
            && usable(f[0])
    }) || v6.lines().any(|line| {
        let f: Vec<_> = line.split_whitespace().collect();
        f.len() >= 10
            && f[1] == "00"
            && f[0] == "0".repeat(32)
            && u32::from_str_radix(f[8], 16).is_ok_and(|flags| flags & 0x201 == 1)
            && usable(f[9])
    })
}

#[cfg(target_os = "linux")]
fn online(tunnel: &str) -> bool {
    // The app's own route lives in table 202, not the physical default table.
    // Unknown OS state must not force a working connection offline.
    let Ok(v4) = std::fs::read_to_string("/proc/net/route") else {
        return true;
    };
    let v6 = std::fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    has_route(&v4, &v6, tunnel, |name| {
        std::fs::read_to_string(format!("/sys/class/net/{name}/carrier"))
            .map_or(true, |s| s.trim() != "0")
    })
}

/// Windows link state. Unknown OS state must not force a working
/// connection offline, so any API/parse failure reports online (same
/// rule as Linux). A gateway is *not* required: point-to-point links
/// (PPPoE/WAN Miniport, mobile broadband, USB tethering) commonly carry
/// the default route with no gateway configured, and requiring one made
/// 0.9.13 declare such machines offline forever — no core ever started,
/// in TUN or local-proxy mode, elevated or not. An up, non-loopback,
/// non-own-TUN adapter with a unicast address (or a gateway) is enough;
/// the exit health monitors catch a genuinely dead uplink.
#[cfg(windows)]
fn online(tunnel: &str) -> bool {
    use std::ffi::c_void;

    const GAA_FLAG_INCLUDE_GATEWAYS: u32 = 0x0080;
    const AF_UNSPEC: u32 = 0;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;

    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetAdaptersAddresses(
            family: u32,
            flags: u32,
            reserved: *mut c_void,
            addresses: *mut u8,
            size: *mut u32,
        ) -> u32;
    }

    let mut size: u32 = 16 * 1024;
    let mut buffer = vec![0u8; size as usize];
    let call = |buffer: &mut [u8], size: &mut u32| unsafe {
        GetAdaptersAddresses(
            AF_UNSPEC,
            GAA_FLAG_INCLUDE_GATEWAYS,
            std::ptr::null_mut(),
            buffer.as_mut_ptr(),
            size,
        )
    };
    let mut result = call(&mut buffer, &mut size);
    if result == ERROR_BUFFER_OVERFLOW {
        buffer = vec![0u8; size as usize];
        result = call(&mut buffer, &mut size);
    }
    if result != 0 {
        return true;
    }
    buffer.truncate(size as usize);
    // Malformed OS data fails open, never offline-forever.
    parse_adapters(&buffer, tunnel).unwrap_or(true)
}

/// Pure parser for a `GetAdaptersAddresses` buffer (64-bit
/// `IP_ADAPTER_ADDRESSES_LH` layout), split out so fixture bytes can
/// test it on any platform. `None` = malformed (caller fails open);
/// `Some(false)` only for a well-formed list with no usable adapter.
/// Also returns a one-line adapter summary for transition logging.
#[cfg(any(windows, test))]
fn parse_adapters(buf: &[u8], tunnel: &str) -> Option<bool> {
    parse_adapters_logged(buf, tunnel).map(|(online, _)| online)
}

#[cfg(any(windows, test))]
fn parse_adapters_logged(buf: &[u8], tunnel: &str) -> Option<(bool, String)> {
    // Field offsets in the 64-bit layout (x86_64/aarch64 agree):
    // Next@8, FirstUnicastAddress@24, Description@64, FriendlyName@72,
    // IfType@100, OperStatus@104, FirstGatewayAddress@208.
    const NEXT: usize = 8;
    const FIRST_UNICAST: usize = 24;
    const DESCRIPTION: usize = 64;
    const FRIENDLY: usize = 72;
    const IF_TYPE: usize = 100;
    const OPER_STATUS: usize = 104;
    const FIRST_GATEWAY: usize = 208;
    const MIN_LEN: usize = 216;
    const IF_OPER_STATUS_UP: u32 = 1;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

    let base = buf.as_ptr() as usize;
    let read_u32 = |offset: usize| -> Option<u32> {
        buf.get(offset..offset + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let read_ptr = |offset: usize| -> Option<usize> {
        buf.get(offset..offset + 8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()) as usize)
    };
    // Resolve an OS pointer to a buffer offset; null is allowed (0),
    // anything outside the buffer is malformed.
    let ptr_offset = |ptr: usize| -> Option<Option<usize>> {
        if ptr == 0 {
            Some(None)
        } else if ptr >= base && ptr < base + buf.len() {
            Some(Some(ptr - base))
        } else {
            None
        }
    };
    let read_wide = |ptr: usize| -> Option<String> {
        let Some(mut offset) = ptr_offset(ptr)? else {
            return Some(String::new());
        };
        let mut units = Vec::new();
        loop {
            let pair = buf.get(offset..offset + 2)?;
            let unit = u16::from_le_bytes(pair.try_into().unwrap());
            if unit == 0 {
                break;
            }
            units.push(unit);
            if units.len() > 512 {
                return None;
            }
            offset += 2;
        }
        Some(String::from_utf16_lossy(&units))
    };

    let mut summary = Vec::new();
    let mut online = false;
    let mut offset = 0usize;
    for _ in 0..256 {
        if buf.len() < MIN_LEN || offset + MIN_LEN > buf.len() {
            return None;
        }
        let length = read_u32(offset)? as usize;
        if length < MIN_LEN {
            return None;
        }
        let if_type = read_u32(offset + IF_TYPE)?;
        let oper = read_u32(offset + OPER_STATUS)?;
        let unicast = ptr_offset(read_ptr(offset + FIRST_UNICAST)?)?;
        let gateway = ptr_offset(read_ptr(offset + FIRST_GATEWAY)?)?;
        let friendly = read_wide(read_ptr(offset + FRIENDLY)?)?;
        let description = read_wide(read_ptr(offset + DESCRIPTION)?)?;
        let own = is_own_tunnel(&friendly, &description, tunnel);
        let usable = oper == IF_OPER_STATUS_UP
            && if_type != IF_TYPE_SOFTWARE_LOOPBACK
            && !own
            && (gateway.is_some() || unicast.is_some());
        summary.push(format!(
            "{friendly}(type={if_type},oper={oper},gw={},unicast={},own_tun={own})",
            gateway.is_some(),
            unicast.is_some()
        ));
        online |= usable;
        match ptr_offset(read_ptr(offset + NEXT)?)? {
            None => return Some((online, summary.join(" "))),
            Some(next) => offset = next,
        }
    }
    None // cyclic/overlong chain: malformed, fail open
}

/// Our own Wintun adapter must not count as the physical link, or losing
/// Wi-Fi while TUN is up would look "online" through the tunnel itself.
/// Match by interface name, or by a Wintun description only when the
/// friendly name also looks like ours — another vendor's Wintun VPN may
/// legitimately be the only uplink.
#[cfg(any(windows, test))]
fn is_own_tunnel(friendly: &str, description: &str, tunnel: &str) -> bool {
    friendly.eq_ignore_ascii_case(tunnel)
        || (description.to_ascii_lowercase().contains("wintun")
            && friendly.to_ascii_lowercase().contains("duru"))
}

pub(super) async fn run(cfg: Config, shutdown: impl Future<Output = ()> + Send) -> Result<()> {
    #[cfg(target_os = "android")]
    let link = LINK.subscribe();
    #[cfg(not(target_os = "android"))]
    let (tx, link) = watch::channel(true);
    #[cfg(any(target_os = "linux", windows))]
    let _poll = {
        let name = cfg.tun.name.clone();
        let initial = online(&name);
        tracing::info!(online = initial, "initial link state");
        tx.send_replace(initial);
        super::AbortOnDrop(tokio::spawn(async move {
            let mut last_tick = std::time::Instant::now();
            loop {
                sleep(Duration::from_secs(1)).await;
                // Sleep/wake: a one-second timer that took far longer
                // means the machine was suspended. Bounce the link so
                // the engine restarts cleanly on the (possibly new)
                // network instead of clinging to dead sockets.
                if last_tick.elapsed() > Duration::from_secs(10) {
                    tracing::info!("wake from sleep detected; restarting engine attempt");
                    tx.send_replace(false);
                    sleep(Duration::from_millis(1100)).await;
                }
                last_tick = std::time::Instant::now();
                let next = online(&name);
                if next != *tx.borrow() {
                    tracing::info!(online = next, "link state changed");
                }
                tx.send_if_modified(|old| {
                    let changed = next != *old;
                    *old = next;
                    changed
                });
            }
        }))
    };
    run_with_link(cfg, link, shutdown).await
}

pub(super) async fn run_with_link(
    mut cfg: Config,
    link: watch::Receiver<bool>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    if cfg.tun.enabled {
        cfg.parked_tun = Some(Arc::default());
    }
    // Desktop Pause flag-file watcher for the whole session (all
    // engines, chains and Auto candidates share the published state).
    // The initial state is read synchronously inside watch().
    let _pause_guard = super::pause::watch(cfg.pause_file_path());
    // A parked TUN front-end (kept across network attempts) must also
    // come down while paused, even when no engine attempt is running
    // to own it, or the system would stay routed into a dead tunnel
    // instead of going direct. On Resume the next attempt restarts it.
    let _parked_pause_guard = {
        let cfg = cfg.clone();
        super::AbortOnDrop(tokio::spawn(async move {
            loop {
                if super::pause::is_paused() {
                    if let Some(handle) = tun::take_parked(&cfg) {
                        tracing::info!(
                            "desktop Pause: stopping the parked TUN front-end so the system goes direct"
                        );
                        tun::stop(handle).await;
                    }
                }
                sleep(Duration::from_millis(250)).await;
            }
        }))
    };
    // Fail-closed from the first second: with TUN + kill switch, install
    // the front-end before the engine bootstraps and park it. Until the
    // engine binds its SOCKS port, system traffic is refused by the
    // tunnel instead of going direct while the user believes the kill
    // switch is already protecting them. Engines reuse the parked
    // front-end; Pause stops it (guard above); shutdown stops it below.
    #[cfg(not(target_os = "android"))]
    if cfg.tun.enabled && cfg.tun.kill_switch && !super::pause::is_paused() {
        let password = match cfg.socks.resolve_password() {
            Ok(password) => password,
            Err(error) if cfg.tun.kill_switch => {
                anyhow::bail!("could not load the SOCKS password for the kill-switch TUN front-end: {error}");
            }
            Err(_) => None,
        };
        match tun::start(&cfg, cfg.socks.listen, password.as_deref()).await {
            Ok(handle) => {
                tracing::info!("TUN front-end installed before bootstrap (fail-closed)");
                tun::release(&cfg, handle).await;
            }
            Err(error) if cfg.tun.kill_switch => {
                // Fail closed honestly: with the kill switch on, never
                // bootstrap direct because the front-end could not start.
                anyhow::bail!("kill switch is on but the TUN front-end could not start: {error}");
            }
            Err(error) => {
                tracing::warn!(%error, "could not pre-install TUN front-end; engine will retry");
            }
        }
    }
    let result = supervise(&cfg, link, shutdown, |attempt, stop| {
        super::attempt(attempt, async move {
            let _ = stop.await;
        })
    })
    .await;
    if let Some(handle) = tun::take_parked(&cfg) {
        tun::stop(handle).await;
    }
    result
}

async fn stable(link: &mut watch::Receiver<bool>, online: bool, delay: Duration) {
    loop {
        if link.wait_for(|value| *value == online).await.is_err() {
            return std::future::pending().await;
        }
        tokio::select! {
            biased;
            _ = link.changed() => continue,
            _ = sleep(delay) => return,
        }
    }
}

fn paused(cfg: &Config, state: &str) -> status::WriterGuard {
    let mut snapshot = status::Snapshot {
        version: env!("CARGO_PKG_VERSION").into(),
        pid: std::process::id(),
        running: true,
        state: state.into(),
        started_at: unix_now(),
        updated_at: unix_now(),
        bootstrap_fraction: 0.,
        bootstrap_ready: false,
        paused: super::pause::is_paused(),
        blocked: false,
        blocked_reason: None,
        mode: cfg.tor.connect_mode,
        backend: cfg.engine.backend.as_str().into(),
        lanes: cfg.tor.lanes,
        socks: cfg.socks.listen.to_string(),
        auto_route: None,
        aether_mode: None,
        bridges: Default::default(),
        tun: status::TunStatus {
            enabled: cfg.tun.enabled,
            // While desktop Pause is engaged the front-end is down and
            // the system is direct, whatever is still parked.
            active: tun::parked(cfg) && !super::pause::is_paused(),
            kill_switch: tun::parked(cfg)
                && !super::pause::is_paused()
                && cfg.tun.kill_switch,
            name: cfg.tun.name.clone(),
            ..Default::default()
        },
    };
    status::WriterGuard::spawn(&cfg.status.path, |publisher| async move {
        loop {
            snapshot.updated_at = unix_now();
            if let Err(e) = publisher.write(&snapshot) {
                tracing::warn!(error=%e, "Failed to publish network state");
            }
            sleep(Duration::from_secs(5)).await;
        }
    })
}

// Own the SOCKS port while the engine is down for a network outage.
// Resumed clients fail promptly and retry after the engine is back;
// during desktop Pause they relay direct instead, like every other
// SOCKS entry point, with the configured credentials still required.
async fn hold_port(cfg: &Config) {
    if let Ok(listener) = tokio::net::TcpListener::bind(cfg.socks.listen).await {
        let credentials = cfg
            .socks
            .resolve_password()
            .ok()
            .flatten()
            .map(|password| (cfg.socks.username.clone(), password));
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break };
                    while sessions.try_join_next().is_some() {}
                    if !super::pause::is_paused() || sessions.len() >= 512 {
                        drop(stream);
                        continue;
                    }
                    let credentials = credentials.clone();
                    let state = super::pause::receiver();
                    sessions.spawn(async move {
                        tokio::select! {
                            _ = super::pause::direct_socks_session(
                                &mut stream,
                                credentials
                                    .as_ref()
                                    .map(|(user, pass)| (user.as_str(), pass.as_str())),
                            ) => {}
                            _ = super::pause::wait_transition(state, true) => {}
                        }
                    });
                }
                Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
            }
        }
    }
    std::future::pending().await
}

/// Restart policy for a failed engine attempt. `None` surfaces the error.
fn retry_delay(recovering: bool, ran: Duration, retries: u32) -> Option<Duration> {
    if retries >= 3 {
        return None;
    }
    if !recovering && ran < Duration::from_secs(15) {
        return None;
    }
    Some(Duration::from_secs(2 << retries))
}

async fn supervise<F, Fut>(
    cfg: &Config,
    mut link: watch::Receiver<bool>,
    shutdown: impl Future<Output = ()>,
    mut start: F,
) -> Result<()>
where
    F: FnMut(Config, oneshot::Receiver<()>) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    tokio::pin!(shutdown);
    let mut recovering = false;
    let mut retries = 0;
    let mut lost = false;
    loop {
        if lost || !*link.borrow_and_update() {
            tracing::info!("Network unavailable, pausing engine");
            let _state = paused(cfg, "paused");
            tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                _ = stable(&mut link, true, Duration::from_millis(1200)) => {}
                _ = hold_port(cfg) => unreachable!(),
            }
            lost = false;
            recovering = true;
            retries = 0;
        }
        let (stop, cancelled) = oneshot::channel();
        let started = tokio::time::Instant::now();
        let attempt = start(cfg.clone(), cancelled);
        tokio::pin!(attempt);
        let result = tokio::select! {
            biased;
            _ = &mut shutdown => {
                let _ = stop.send(());
                return attempt.await;
            }
            _ = stable(&mut link, false, Duration::from_millis(1500)) => {
                let _ = stop.send(());
                let _ = attempt.await;
                // The link may already be back by the time shutdown finishes.
                // Still wait for the full quiet window before starting again.
                lost = true;
                continue;
            }
            result = &mut attempt => result,
        };
        if !*link.borrow() {
            continue;
        }
        // Bounded crash recovery: an engine that ran healthily and then
        // died (sidecar crash, network stack reset, sleep/wake) is
        // restarted with backoff instead of leaving the user disconnected
        // with no warning. Quick startup failures (bad config, missing
        // sidecar) are not retried outside network recovery, and three
        // consecutive failures always surface the real error — no restart
        // loops, no silent direct traffic while retrying (the SOCKS port
        // is held and rejects, TUN stays parked/fail-closed).
        if started.elapsed() > Duration::from_secs(240) {
            retries = 0;
            recovering = false;
        }
        let Some(delay) = retry_delay(recovering, started.elapsed(), retries) else {
            return result;
        };
        if let Err(error) = &result {
            tracing::warn!(%error, retry = retries + 1, "engine attempt failed; restarting with backoff");
        }
        let _state = paused(cfg, "retrying");
        retries += 1;
        tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            _ = link.changed() => lost = true,
            _ = sleep(delay) => {},
            _ = hold_port(cfg) => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[test]
    #[cfg(target_os = "linux")]
    fn ignores_own_tunnel_reject_routes_and_unplugged_links() {
        let v4 = "Iface Destination\nduru0 00000000 00 0001 0 0 0 00000000\nwlan0 00000000 00 0003 0 0 1 00000000";
        let v6 = "00000000000000000000000000000000 00 0 00 0 0 0 0 00000201 lo";
        assert!(!has_route(v4, v6, "duru0", |name| name != "wlan0"));
        assert!(has_route(v4, v6, "duru0", |_| true));
        assert!(has_route(
            "",
            &v6.replace("201 lo", "003 eth0"),
            "duru0",
            |_| true
        ));
    }

    #[test]
    fn own_tunnel_adapter_is_not_the_physical_link() {
        assert!(is_own_tunnel("duru0", "Wintun Userspace Tunnel", "duru0"));
        // Another vendor's Wintun VPN can be the only uplink; do not
        // exclude it just for being Wintun.
        assert!(!is_own_tunnel("Ethernet 2", "Wintun Userspace Tunnel", "duru0"));
        assert!(!is_own_tunnel("Wi-Fi", "Intel Wi-Fi 6 AX200", "duru0"));
    }


    /// Build a one-adapter GetAdaptersAddresses fixture at the exact
    /// 64-bit offsets the parser reads.
    fn adapter_fixture(
        if_type: u32,
        oper: u32,
        gateway: bool,
        unicast: bool,
        friendly: &str,
        description: &str,
    ) -> Vec<u8> {
        let mut buf = vec![0u8; 1024];
        let base = buf.as_ptr() as usize;
        let put_u32 = |buf: &mut [u8], off: usize, v: u32| {
            buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        let put_ptr = |buf: &mut [u8], off: usize, target: usize| {
            buf[off..off + 8].copy_from_slice(&((base + target) as u64).to_le_bytes());
        };
        put_u32(&mut buf, 0, 216); // Length
        put_u32(&mut buf, 100, if_type);
        put_u32(&mut buf, 104, oper);
        if unicast {
            put_ptr(&mut buf, 24, 600);
        }
        if gateway {
            put_ptr(&mut buf, 208, 640);
        }
        for (off, text) in [(72usize, friendly), (64usize, description)] {
            let target = if off == 72 { 700 } else { 800 };
            put_ptr(&mut buf, off, target);
            for (i, unit) in text.encode_utf16().enumerate() {
                buf[target + i * 2..target + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
            }
        }
        buf
    }

    #[test]
    fn windows_adapter_parser_accepts_gatewayless_uplink() {
        // PPPoE/WAN Miniport: up, unicast, no gateway — 0.9.13 read
        // this as offline forever and no core ever started.
        let buf = adapter_fixture(23, 1, false, true, "Broadband Connection", "WAN Miniport (PPPOE)");
        assert_eq!(parse_adapters(&buf, "duru0"), Some(true));
        let buf = adapter_fixture(71, 1, true, true, "Wi-Fi", "Intel Wi-Fi 6 AX200");
        assert_eq!(parse_adapters(&buf, "duru0"), Some(true));
    }

    #[test]
    fn windows_adapter_parser_rejects_loopback_down_and_own_tunnel() {
        assert_eq!(
            parse_adapters(&adapter_fixture(24, 1, true, true, "Loopback", "Software Loopback"), "duru0"),
            Some(false)
        );
        assert_eq!(
            parse_adapters(&adapter_fixture(71, 2, true, true, "Wi-Fi", "Intel"), "duru0"),
            Some(false)
        );
        assert_eq!(
            parse_adapters(&adapter_fixture(53, 1, true, true, "duru0", "Wintun Userspace Tunnel"), "duru0"),
            Some(false)
        );
        // Up but no address at all is not an uplink.
        assert_eq!(
            parse_adapters(&adapter_fixture(71, 1, false, false, "Wi-Fi", "Intel"), "duru0"),
            Some(false)
        );
    }

    #[test]
    fn windows_adapter_parser_fails_open_on_malformed() {
        assert_eq!(parse_adapters(&[0u8; 64], "duru0"), None);
        let mut buf = adapter_fixture(71, 1, true, true, "Wi-Fi", "Intel");
        // Next points outside the buffer.
        buf[8..16].copy_from_slice(&0xdead_beef_u64.to_le_bytes());
        assert_eq!(parse_adapters(&buf, "duru0"), None);
        // Off-by-one trap: Mtu@96 = 1 must not read as OperStatus.
        let mut buf = adapter_fixture(71, 2, true, true, "Wi-Fi", "Intel");
        buf[96..100].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse_adapters(&buf, "duru0"), Some(false));
    }

    #[test]
    fn crash_restart_is_bounded_and_skips_startup_failures() {
        // Bad config / missing sidecar: fail fast, no loop.
        assert_eq!(retry_delay(false, Duration::from_secs(2), 0), None);
        // Healthy run then crash: bounded backoff 2s, 4s, 8s, then surface.
        assert_eq!(retry_delay(false, Duration::from_secs(600), 0), Some(Duration::from_secs(2)));
        assert_eq!(retry_delay(false, Duration::from_secs(600), 1), Some(Duration::from_secs(4)));
        assert_eq!(retry_delay(false, Duration::from_secs(600), 2), Some(Duration::from_secs(8)));
        assert_eq!(retry_delay(false, Duration::from_secs(600), 3), None);
        // Network recovery keeps its previous quick-retry behaviour.
        assert_eq!(retry_delay(true, Duration::from_secs(1), 0), Some(Duration::from_secs(2)));
        assert_eq!(retry_delay(true, Duration::from_secs(1), 3), None);
    }

    #[tokio::test]
    async fn startup_offline_rejects_stale_connections_and_does_not_restart_on_cancel() {
        let mut cfg = Config::default();
        let dir = std::env::temp_dir().join(format!("duru-offline-{}", std::process::id()));
        cfg.status.path = dir.join("status.json");
        cfg.socks.listen = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let addr = cfg.socks.listen;
        let (network, link) = watch::channel(false);
        let (cancel, stop) = oneshot::channel();
        let task = tokio::spawn(async move {
            supervise(
                &cfg,
                link,
                async {
                    let _ = stop.await;
                },
                |_, _| async { panic!("unexpected engine startup") },
            )
            .await
            .unwrap()
        });
        timeout(Duration::from_secs(3), async {
            let client = loop {
                if let Ok(client) = tokio::net::TcpStream::connect(addr).await {
                    break client;
                }
                sleep(Duration::from_millis(20)).await;
            };
            client.readable().await.unwrap();
            assert_eq!(client.try_read(&mut [0; 1]).unwrap(), 0);
            network.send_replace(true);
            sleep(Duration::from_millis(150)).await;
            cancel.send(()).unwrap();
            task.await.unwrap();
            assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        })
        .await
        .unwrap();
        let _ = std::fs::remove_dir(dir);
    }

    #[tokio::test]
    async fn pause_resumes_once_and_manual_stop_cancels_pending_resume() {
        let mut cfg = Config::default();
        let dir = std::env::temp_dir().join(format!("duru-link-{}", std::process::id()));
        cfg.status.path = dir.join("status.json");
        cfg.socks.listen = "127.0.0.1:0".parse().unwrap();
        let path = cfg.status.path.clone();
        let (network, link) = watch::channel(true);
        let (cancel, stop) = oneshot::channel();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            supervise(
                &cfg,
                link,
                async {
                    let _ = stop.await;
                },
                move |_, signal| {
                    let tx = tx.clone();
                    async move {
                        tx.send(true).unwrap();
                        signal.await.unwrap();
                        tx.send(false).unwrap();
                        Ok(())
                    }
                },
            )
            .await
            .unwrap()
        });
        timeout(Duration::from_secs(8), async {
            assert_eq!(rx.recv().await, Some(true));
            network.send_replace(false);
            sleep(Duration::from_millis(100)).await;
            network.send_replace(true);
            sleep(Duration::from_millis(900)).await;
            assert!(rx.try_recv().is_err());
            network.send_replace(false);
            assert_eq!(rx.recv().await, Some(false));
            while !path.exists() {
                sleep(Duration::from_millis(20)).await;
            }
            let status: status::Snapshot =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(status.state, "paused");
            network.send_replace(true);
            assert_eq!(rx.recv().await, Some(true));
            network.send_replace(false);
            assert_eq!(rx.recv().await, Some(false));
            cancel.send(()).unwrap();
            network.send_replace(true);
            task.await.unwrap();
            assert!(rx.recv().await.is_none());
            assert!(!path.exists());
        })
        .await
        .unwrap();
        let _ = std::fs::remove_dir(dir);
    }
}
