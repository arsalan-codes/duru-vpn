//! TUN mode: system-wide TCP routing through Tor.
//!
//! `tun2proxy` creates a TUN device and forwards its TCP streams to our local
//! SOCKS5 listener, where Arti sends them through Tor. This module owns the
//! network plumbing around it:
//!
//! * a policy-routing table (202) that sends all traffic to the TUN device,
//! * a bypass mark for the engine's own Tor connections (`SO_MARK`, set in
//!   [`super::runtime`]) so relays stay reachable,
//! * fake-IP DNS: DNS queries are marked so they follow the TUN table and are
//!   answered by tun2proxy's virtual resolver; the fake IP maps back to the
//!   hostname, which Tor resolves at the exit,
//! * an nftables kill switch (fail closed) plus DHCP/DNS marking,
//! * fail-fast IPv6,
//! * teardown and crash recovery.
//!
//! Reserved names: routing table 202, ip rule priorities 20000-20099, nft
//! table `inet duru_vpn`, and packet marks 0x7a01-0x7a03.
//!
//! Desktop Pause stops the front-end entirely (see [`PausableTun`]) so
//! the system goes direct and unprotected with the engine warm; Resume
//! starts the same front-end again.
//!
//! On Windows there is no tun2proxy/nftables path: the bundled sing-box
//! core runs as a TUN front-end instead (Wintun adapter, `auto_route`,
//! fake-IP DNS, process-name split tunneling) and forwards into the same
//! local SOCKS listener every engine exposes. Engine processes bypass by
//! name, which is what makes Lantern and arbitrary chains work there.
//! It requires an elevated process; routes and the strict-route firewall
//! rules live and die with the sing-box process.

#[cfg(not(windows))]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
#[cfg(not(windows))]
use tokio::io::AsyncWriteExt;
use tproxy_config::IpCidr;
#[cfg(not(windows))]
use tproxy_config::{TUN_IPV4, TUN_NETMASK};
use tracing::{debug, info, warn};
use tun2proxy::CancellationToken;
#[cfg(not(windows))]
use tun2proxy::{ArgDns, Args, LevelFilter, ProxyParameters, ProxyType, UserKey};

use super::runtime::ENGINE_MARK;
use super::sidecar::ChildProcess;
use crate::config::{AppBypassMode, Config, LAN_BYPASS_V4, TunDns};

/// Routing table used for the TUN default route.
pub const TABLE: &str = "202";
/// ip rule priorities reserved by Duru VPN.
const RULE_BAND_START: u32 = 20_000;
const RULE_BAND_END: u32 = 20_100;
const RULE_ENGINE: u32 = 20_000;
const RULE_DNS: u32 = 20_001;
const RULE_DHCP: u32 = 20_002;
const RULE_BYPASS_BASE: u32 = 20_010;
const RULE_BYPASS_LIMIT: usize = 80;
const RULE_CATCH_ALL: u32 = 20_099;

/// Packets marked for the DNS detour (to the TUN table).
pub const DNS_MARK: u32 = 0x7a02;
/// Packets marked as DHCP (to the main table, so leases keep renewing).
pub const DHCP_MARK: u32 = 0x7a03;

const NFT_TABLE: &str = "duru_vpn";
const CAP_NET_ADMIN: u32 = 12;

/// A running TUN forwarder together with its network configuration.
/// Linux/Android run tun2proxy in-process (`task`); Windows owns the
/// sing-box front-end child process and its generated config file.
pub struct TunHandle {
    pub name: String,
    cancel: CancellationToken,
    task: Option<tokio::task::JoinHandle<std::io::Result<usize>>>,
    child: Option<ChildProcess>,
    config_path: Option<PathBuf>,
    network_cleaned: bool,
    /// Hash of the generated front-end config this handle was started
    /// with; a parked handle is only reused for an identical config.
    fingerprint: u64,
}

/// Fingerprint of everything the parked front-end was configured with
/// (SOCKS listen/auth, DNS, bypass lists, kill switch, bridge routes).
/// Reusing a parked handle across a config change silently kept the
/// old settings for the whole session.
fn config_fingerprint(cfg: &Config, socks_listen: SocketAddr, password: Option<&str>) -> u64 {
    use std::hash::{Hash, Hasher};
    let bypass = effective_bypass(cfg).unwrap_or_default();
    let config = singbox_tun_config(cfg, socks_listen, password, &bypass);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    config.to_string().hash(&mut hasher);
    hasher.finish()
}

impl std::fmt::Debug for TunHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunHandle")
            .field("name", &self.name)
            .field("child", &self.child.is_some())
            .field("network_cleaned", &self.network_cleaned)
            .finish_non_exhaustive()
    }
}

impl TunHandle {
    pub(crate) async fn wait_for_exit(&mut self) -> std::result::Result<usize, String> {
        if let Some(child) = self.child.as_mut() {
            // The sing-box front-end only exits on failure or when we stop
            // it; either way the tunnel is gone.
            return match child.wait().await {
                Ok(status) => Err(format!("the sing-box TUN front-end exited ({status})")),
                Err(err) => Err(format!("failed to wait for the sing-box TUN front-end: {err}")),
            };
        }
        let Some(task) = self.task.as_mut() else {
            return std::future::pending().await;
        };
        let result = task.await;
        self.task = None;
        match result {
            Ok(Ok(sessions)) => Ok(sessions),
            Ok(Err(err)) => Err(err.to_string()),
            Err(err) => Err(format!("the forwarder task failed: {err}")),
        }
    }

    fn is_finished(&mut self) -> bool {
        if let Some(child) = self.child.as_mut() {
            return child.is_finished();
        }
        self.task.as_ref().is_some_and(|task| task.is_finished())
    }
}

impl Drop for TunHandle {
    fn drop(&mut self) {
        // Dropping the engine future must not leave the forwarder task or the
        // routing/nftables rules behind (Android aborts the engine task if it
        // does not stop cooperatively). The Windows child is killed by
        // `ChildProcess`'s own drop; its routes die with the process.
        self.cancel.cancel();
        if let Some(task) = &self.task {
            task.abort();
        }
        if let Some(path) = &self.config_path {
            let _ = std::fs::remove_file(path);
        }
        if !self.network_cleaned && tokio::runtime::Handle::try_current().is_ok() {
            self.network_cleaned = true;
            tokio::spawn(async {
                if let Err(err) = cleanup().await {
                    warn!(error = %err, "failed to remove TUN network state on drop");
                }
            });
        }
    }
}

/// Check whether the current process may reconfigure the network.
/// On Windows that means the process token is elevated (administrator);
/// checked directly against advapi32 so no extra dependency is needed.
/// Any failure is treated as "not elevated" (fail closed).
#[cfg(windows)]
pub fn has_net_admin() -> bool {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(
            token: Handle,
            class: u32,
            info: *mut c_void,
            len: u32,
            returned: *mut u32,
        ) -> i32;
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
    }
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION: u32 = 20;
    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }
    unsafe {
        let mut token: Handle = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TokenElevation {
            token_is_elevated: 0,
        };
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION,
            &mut elevation as *mut TokenElevation as *mut c_void,
            std::mem::size_of::<TokenElevation>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        ok != 0 && elevation.token_is_elevated != 0
    }
}

/// Platform-correct explanation when TUN mode lacks the rights it needs.
pub(crate) fn admin_required_message() -> &'static str {
    #[cfg(windows)]
    {
        "System tunnel requires an elevated (administrator) process on Windows: restart Duru VPN as administrator, or disable TUN mode"
    }
    #[cfg(not(windows))]
    {
        "TUN mode requires CAP_NET_ADMIN; run as root or allow it with `sudo setcap cap_net_admin=ep $(command -v duru-vpn)`, or disable TUN mode"
    }
}

#[cfg(unix)]
pub fn has_net_admin() -> bool {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return unsafe { libc::geteuid() } == 0;
    };
    let Some(caps) = status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
    else {
        return unsafe { libc::geteuid() } == 0;
    };
    let Ok(bits) = u64::from_str_radix(caps.trim(), 16) else {
        return false;
    };
    bits & (1u64 << CAP_NET_ADMIN) != 0
}

/// The address tun2proxy should use to reach our SOCKS5 listener. A wildcard
/// bind is reachable through loopback.
pub fn connectable_addr(listen: SocketAddr) -> SocketAddr {
    if !listen.ip().is_unspecified() {
        return listen;
    }
    let ip = match listen {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
    };
    SocketAddr::new(ip, listen.port())
}

/// Effective bypass ranges: the private LAN ranges (when `bypass_lan` is on)
/// plus the user's `tun.bypass` entries, without duplicates.
pub fn effective_bypass(cfg: &Config) -> Result<Vec<IpCidr>> {
    let mut seen = BTreeSet::new();
    let mut list = Vec::new();

    if cfg.tun.bypass_enabled && cfg.tun.bypass_lan {
        for raw in LAN_BYPASS_V4 {
            let cidr: IpCidr = raw.parse().expect("built-in CIDR is valid");
            if seen.insert(cidr.to_string()) {
                list.push(cidr);
            }
        }
    }
    // Pluggable transports must reach their endpoints even when the user
    // disables all personal exclusions.
    let mut routes = if cfg.tun.bypass_enabled { cfg.tun.parsed_bypass()? } else { Vec::new() };
    for endpoint in &cfg.bridge_routes {
        routes.push(endpoint.parse().context("invalid bridge endpoint")?);
    }
    for cidr in routes {
        if seen.insert(cidr.to_string()) {
            list.push(cidr);
        }
    }
    if list.len() > RULE_BYPASS_LIMIT {
        bail!(
            "too many bypass ranges ({}); tun.bypass accepts at most {RULE_BYPASS_LIMIT} entries",
            list.len()
        );
    }
    Ok(list)
}

/// Engine processes that must never be routed into the Windows TUN
/// front-end: Duru itself, its UI, and every bundled sidecar core. This
/// process-name bypass is the Windows equivalent of the Linux SO_MARK
/// bypass, and it is what lets Lantern and arbitrary chains use the
/// system tunnel there.
pub const WINDOWS_ENGINE_PROCESSES: &[&str] = &[
    "duru-vpn.exe",
    "duru-vpn-ui.exe",
    "lantern.exe",
    "xray.exe",
    "sing-box.exe",
    "aether.exe",
    "duru-vpn-psiphon.exe",
    "lyrebird.exe",
    "conjure.exe",
    "conjure-client.exe",
    "obfs4proxy.exe",
    "snowflake-client.exe",
    "webtunnel-client.exe",
    "meek-client.exe",
    "webtunnel.exe",
    "snowflake.exe",
    "meek.exe",
];

/// Fake IPv6 range paired with `tun.virtual_dns_pool` for AAAA answers.
const FAKEIP_V6_RANGE: &str = "fc00::/18";

/// CIDR text sing-box accepts. `IpCidr`'s `Display` drops the prefix for
/// host routes (`255.255.255.255/32` prints as `255.255.255.255`), and
/// sing-box decodes `route_exclude_address` with `netip.ParsePrefix`,
/// which rejects a bare address and kills the whole TUN front-end.
/// Always emit an explicit prefix: `/32` for IPv4 hosts, `/128` for
/// IPv6 hosts, and leave real ranges untouched.
fn prefix_string(cidr: &IpCidr) -> String {
    let text = cidr.to_string();
    if text.contains('/') {
        text
    } else if cidr.is_ipv6() {
        format!("{text}/128")
    } else {
        format!("{text}/32")
    }
}

/// Generated sing-box configuration for the Windows system tunnel. Pure
/// (no I/O, no cfg) so it is unit-testable on every platform; the Windows
/// starter writes it to `data_dir/duru-tun-singbox.json` and runs the
/// bundled `sing-box.exe` with it.
///
/// Routing order matters:
/// * engine (and, in exclude mode, user-selected) processes go direct;
///   their DNS still arrives via svchost.exe and is hijacked to fake
///   IPs, so the direct outbound re-resolves through the explicit
///   bootstrap resolver (detour direct), never the system resolver;
/// * in `only` mode only the selected processes get DNS hijacking and
///   the proxy outbound; everything else is direct;
/// * fake-IP destinations are pinned to the proxy before the private-IP
///   rule, in case the fake pool overlaps a private range.
pub fn singbox_tun_config(
    cfg: &Config,
    socks_listen: SocketAddr,
    socks_password: Option<&str>,
    bypass: &[IpCidr],
) -> Value {
    let proxy_addr = connectable_addr(socks_listen);
    let only_selected = cfg.tun.bypass_enabled
        && cfg.tun.bypass_mode == AppBypassMode::Only
        && !cfg.tun.bypass_processes.is_empty();

    let mut direct_processes: Vec<String> = WINDOWS_ENGINE_PROCESSES
        .iter()
        .map(|name| name.to_string())
        .collect();
    if cfg.tun.bypass_enabled && !only_selected {
        for name in &cfg.tun.bypass_processes {
            if !direct_processes
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(name))
            {
                direct_processes.push(name.clone());
            }
        }
    }

    // Windows DNS design (all modes): fake-IP for proxied apps plus an
    // explicit bootstrap resolver that dials direct. Engine/excluded
    // processes cannot be protected by the process rule for DNS —
    // Windows sends getaddrinfo queries from svchost.exe (Dnscache),
    // not from the engine process — so their hostnames arrive here,
    // get fake IPs, and the direct outbound re-resolves the domain.
    // That re-resolution must never go through the TUN/system resolver
    // (deadlock/leak); the bootstrap resolver detours direct, which
    // leaks nothing new because those domains are direct anyway.
    // OverTcp/Direct DNS modes still apply on Linux/Android; on
    // Windows they deadlocked or leaked under the parked front-end.
    let dns_servers = vec![
        json!({
            "type": "fakeip",
            "tag": "fakeip",
            "inet4_range": cfg.tun.virtual_dns_pool,
            "inet6_range": FAKEIP_V6_RANGE,
        }),
        json!({
            "type": "udp",
            "tag": "bootstrap",
            "server": cfg.tun.dns_addr.to_string(),
            "server_port": 53,
            "detour": "direct",
        }),
        json!({ "type": "local", "tag": "local" }),
    ];

    let mut rules: Vec<Value> = vec![json!({ "action": "sniff" })];
    rules.push(json!({
        "process_name": direct_processes,
        "outbound": "direct",
    }));
    // Always hijack DNS: queries come from svchost.exe, so a
    // process-keyed DNS rule can never match the selected/engine app.
    rules.push(json!({
        "protocol": "dns",
        "action": "hijack-dns",
    }));
    {

        rules.push(json!({
            "ip_cidr": [cfg.tun.virtual_dns_pool, FAKEIP_V6_RANGE],
            "outbound": "proxy",
        }));
    }
    if cfg.tun.bypass_enabled && cfg.tun.bypass_lan {
        rules.push(json!({
            "ip_is_private": true,
            "outbound": "direct",
        }));
    }
    if only_selected {
        rules.push(json!({
            "process_name": cfg.tun.bypass_processes,
            "outbound": "proxy",
        }));
    }

    let mut socks_outbound = json!({
        "type": "socks",
        "tag": "proxy",
        "server": proxy_addr.ip().to_string(),
        "server_port": proxy_addr.port(),
        "version": "5",
    });
    if let Some(password) = socks_password {
        socks_outbound["username"] = json!(cfg.socks.username);
        socks_outbound["password"] = json!(password);
    }

    let mut tun_inbound = json!({
        "type": "tun",
        "tag": "tun-in",
        "interface_name": cfg.tun.name,
        "address": ["172.19.0.1/30", "fdfe:dcba:9876::1/126"],
        "mtu": cfg.tun.mtu,
        "auto_route": true,
        "strict_route": cfg.tun.kill_switch || cfg.tun.ip_leak_protection,
        "stack": "system",
    });
    if !bypass.is_empty() {
        tun_inbound["route_exclude_address"] = json!(
            bypass.iter().map(prefix_string).collect::<Vec<_>>()
        );
    }

    let log = if cfg.log.level == "off" {
        json!({ "disabled": true })
    } else {
        let level = match cfg.log.level.as_str() {
            "trace" | "debug" | "info" | "warn" | "error" => cfg.log.level.as_str(),
            _ => "info",
        };
        json!({ "level": level, "timestamp": true })
    };

    json!({
        "log": log,
        "dns": {
            "servers": dns_servers,
            "rules": [
                // Short TTL: fake IPs must not outlive a Pause/Resume
                // front-end restart in the Windows Dnscache.
                { "query_type": ["A", "AAAA"], "server": "fakeip", "rewrite_ttl": 1 },
                // Non-A/AAAA (HTTPS/SVCB, TXT, PTR…) is rejected
                // instead of leaking to the local resolver.
                { "action": "reject" },
            ],
            "final": "bootstrap",
            // sing-box >= 1.14 (bundled: 1.14.10) per-query timeout;
            // the 10s default made a dead bootstrap resolver stall
            // direct-outbound re-resolution for 10s per name. There is
            // no fallback-resolver schema for `domain_resolver` in
            // 1.14 (single server tag; evaluate/respond only apply to
            // DNS-rule queries, which here are fake-IP/reject), so a
            // second bootstrap server would be a no-op — the short
            // timeout is the honest bound instead.
            "timeout": "3s",
        },
        "inbounds": [tun_inbound],
        "outbounds": [
            socks_outbound,
            { "type": "direct", "tag": "direct", "domain_resolver": "bootstrap" },
        ],
        "route": {
            "rules": rules,
            "final": if only_selected { "direct" } else { "proxy" },
            "auto_detect_interface": true,
            "default_domain_resolver": "bootstrap",
        },
    })
}

/// Policy rules as `(family, priority, match-and-action)`.
///
/// Priority order matters: the engine's marked traffic is evaluated first,
/// then DNS, then bypass destinations, and everything else goes to the TUN
/// table. IPv6 has no TUN route, so its catch-all lands on the unreachable
/// route in table 202 (fail fast).
pub fn rule_plan(bypass: &[IpCidr]) -> Vec<(&'static str, u32, String)> {
    let engine = format!("fwmark 0x{ENGINE_MARK:x}/0xffffffff lookup main");
    let dns = format!("fwmark 0x{DNS_MARK:x}/0xffffffff lookup {TABLE}");
    let dhcp = format!("fwmark 0x{DHCP_MARK:x}/0xffffffff lookup main");
    let mut rules = vec![
        ("-4", RULE_ENGINE, engine.clone()),
        ("-6", RULE_ENGINE, engine),
        ("-4", RULE_DNS, dns.clone()),
        ("-6", RULE_DNS, dns),
        ("-4", RULE_DHCP, dhcp),
    ];
    for (index, cidr) in bypass.iter().take(RULE_BYPASS_LIMIT).enumerate() {
        let family = if cidr.is_ipv6() { "-6" } else { "-4" };
        rules.push((
            family,
            RULE_BYPASS_BASE + index as u32,
            format!("to {cidr} lookup main"),
        ));
    }
    rules.push(("-4", RULE_CATCH_ALL, format!("lookup {TABLE}")));
    rules.push(("-6", RULE_CATCH_ALL, format!("lookup {TABLE}")));
    rules
}

/// nftables script installed for TUN mode. A pure function so the rules can
/// be unit tested without touching the network.
pub fn nft_script(cfg: &Config, bypass: &[IpCidr]) -> String {
    let name = cfg.tun.name.as_str();
    let v4: Vec<String> = bypass
        .iter()
        .filter(|cidr| !cidr.is_ipv6())
        .map(ToString::to_string)
        .collect();
    let v6: Vec<String> = bypass
        .iter()
        .filter(|cidr| cidr.is_ipv6())
        .map(ToString::to_string)
        .collect();

    let mut script = String::new();
    // Create-then-delete makes the replacement atomic and works whether or
    // not a stale table from an earlier run exists.
    script.push_str(&format!(
        "table inet {NFT_TABLE}\ndelete table inet {NFT_TABLE}\ntable inet {NFT_TABLE} {{\n"
    ));
    script.push_str("  chain route_marks {\n    type route hook output priority mangle; policy accept;\n");
    script.push_str(&format!("    meta mark 0x{ENGINE_MARK:x} accept\n"));
    script.push_str(&format!(
        "    udp sport 68 udp dport 67 meta mark set 0x{DHCP_MARK:x}\n"
    ));
    script.push_str(&format!(
        "    tcp dport 53 meta mark set 0x{DNS_MARK:x}\n"
    ));
    script.push_str(&format!(
        "    udp dport 53 meta mark set 0x{DNS_MARK:x}\n"
    ));
    script.push_str("  }\n");

    // tun2proxy only remaps DNS addressed to private resolvers. Pin other
    // system resolvers too, leaving local stubs and engine sockets alone.
    if let (TunDns::OverTcp, IpAddr::V4(ip)) = (cfg.tun.dns, cfg.tun.dns_addr) {
        script.push_str(&format!(
            "  chain dns_service {{\n    type nat hook output priority dstnat; policy accept;\n    meta mark 0x{DNS_MARK:x} ip daddr != 127.0.0.0/8 dnat ip to {ip}\n  }}\n"
        ));
    }
    // Guard DNS and IPv6 even with the broader kill switch turned off.
    // Preserve explicit IPv6 exclusions, but never let them divert DNS.
    if cfg.tun.ip_leak_protection {
        script.push_str("  chain leak_guard {\n    type filter hook output priority filter; policy accept;\n");
        script.push_str(&format!(
            "    oifname \"lo\" accept\n    oifname \"{name}\" accept\n    meta mark 0x{ENGINE_MARK:x} accept\n    meta mark 0x{DNS_MARK:x} drop\n"
        ));
        if !v6.is_empty() {
            script.push_str(&format!("    ip6 daddr {{ {} }} accept\n", v6.join(", ")));
        }
        script.push_str("    meta nfproto ipv6 drop\n  }\n");
    }

    if cfg.tun.kill_switch {
        script.push_str("  chain killswitch {\n    type filter hook output priority filter; policy accept;\n");
        script.push_str("    oifname \"lo\" accept\n");
        script.push_str(&format!("    meta mark 0x{ENGINE_MARK:x} accept\n"));
        script.push_str(&format!("    meta mark 0x{DHCP_MARK:x} accept\n"));
        script.push_str(&format!("    oifname \"{name}\" accept\n"));
        if !v4.is_empty() {
            script.push_str(&format!("    ip daddr {{ {} }} accept\n", v4.join(", ")));
        }
        if !v6.is_empty() {
            script.push_str(&format!("    ip6 daddr {{ {} }} accept\n", v6.join(", ")));
        }
        script.push_str("    counter drop\n  }\n");
    }
    script.push_str("}\n");
    script
}

/// File capabilities do not survive `execve` into the helper programs
/// (`ip`, `nft`): without this, the engine has CAP_NET_ADMIN but its children
/// fail with EPERM. Runs in the forked child (pre-exec): adds the capability
/// to the inheritable set and raises it into the ambient set, which the
/// kernel preserves across exec of a non-privileged binary. Best-effort:
/// when the capability is not in the permitted set (e.g. no file cap), the
/// helper runs unprivileged and reports its own error.
#[cfg(target_os = "linux")]
pub(crate) fn raise_net_admin_ambient() -> std::io::Result<()> {
    #[repr(C)]
    struct Header {
        version: u32,
        pid: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Data {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    const VERSION_3: u32 = 0x2008_0522;
    const PR_CAP_AMBIENT: i32 = 47;
    const PR_CAP_AMBIENT_RAISE: usize = 2;

    let mut header = Header {
        version: VERSION_3,
        pid: 0,
    };
    let mut data = [Data::default(); 2];
    let rc = unsafe {
        libc::syscall(
            libc::SYS_capget,
            &mut header as *mut Header,
            data.as_mut_ptr(),
        )
    };
    if rc != 0 || data[0].permitted & (1u32 << CAP_NET_ADMIN) == 0 {
        return Ok(());
    }
    data[0].inheritable |= 1u32 << CAP_NET_ADMIN;
    let rc = unsafe {
        libc::syscall(
            libc::SYS_capset,
            &header as *const Header,
            data.as_ptr(),
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let rc = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            PR_CAP_AMBIENT,
            PR_CAP_AMBIENT_RAISE,
            CAP_NET_ADMIN,
            0usize,
            0usize,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Let child processes inherit CAP_NET_ADMIN through exec.
pub(crate) fn inherit_net_admin(cmd: &mut tokio::process::Command) {
    #[cfg(target_os = "linux")]
    unsafe {
        cmd.pre_exec(raise_net_admin_ambient);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cmd;
}

#[cfg(not(windows))]
async fn run_cmd(program: &str, args: &[&str]) -> Result<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    inherit_net_admin(&mut command);
    let output = command
        .output()
        .await
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                let package = if program == "nft" {
                    "nftables"
                } else {
                    "iproute2"
                };
                anyhow::anyhow!("`{program}` was not found; install {package} to use TUN mode")
            } else {
                anyhow::anyhow!("failed to run `{program}`: {err}")
            }
        })?;
    if !output.status.success() {
        bail!(
            "`{program} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Flush a routing table, tolerating the kernel's "table does not exist"
/// reply for tables that have never been used.
#[cfg(not(windows))]
async fn flush_table(family: &str) -> Result<()> {
    match run_cmd("ip", &[family, "route", "flush", "table", TABLE]).await {
        Ok(_) => Ok(()),
        Err(err) => {
            let text = err.to_string();
            if text.contains("FIB table does not exist") {
                Ok(())
            } else {
                Err(err)
            }
        }
    }
}

/// True when the kernel knows an interface with this name.
#[cfg(not(windows))]
async fn interface_exists(name: &str) -> bool {
    run_cmd("ip", &["link", "show", "dev", name]).await.is_ok()
}

/// tun2proxy is started with `setup = false` (we install our own routes), so
/// the interface is created without an address and stays down until we
/// configure it here. The addressing matches tun2proxy's userspace stack.
#[cfg(not(windows))]
async fn configure_interface(cfg: &Config) -> Result<()> {
    let tun = cfg.tun.name.as_str();
    let prefix = match TUN_NETMASK {
        IpAddr::V4(mask) => u32::from(mask).count_ones(),
        IpAddr::V6(_) => 24,
    };
    let address = format!("{TUN_IPV4}/{prefix}");
    let mtu = cfg.tun.mtu.to_string();

    let mut last_error = None;
    for _ in 0..10 {
        let attempt = async {
            run_cmd("ip", &["addr", "replace", &address, "dev", tun]).await?;
            run_cmd("ip", &["link", "set", "dev", tun, "mtu", &mtu, "up"]).await
        }
        .await;
        match attempt {
            Ok(_) => return Ok(()),
            Err(err) => {
                last_error = Some(err);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow!("could not configure `{tun}`")))
}

#[cfg(not(windows))]
async fn nft_run(script: &str) -> Result<()> {
    let mut command = tokio::process::Command::new("nft");
    command
        .arg("-f")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    inherit_net_admin(&mut command);
    let mut child = command
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!("`nft` was not found; install nftables to use TUN mode")
            } else {
                anyhow::anyhow!("failed to run `nft`: {err}")
            }
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        // A syntax error makes nft exit early; keep waiting for its stderr.
        let _ = stdin.write_all(script.as_bytes()).await;
    }
    let output = child
        .wait_with_output()
        .await
        .context("failed to wait for nft")?;
    if !output.status.success() {
        bail!(
            "nft failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Windows keeps no persistent TUN state of ours: the Wintun adapter,
/// auto routes and strict-route firewall rules belong to the sing-box
/// front-end process and disappear when it exits. Deliberately do not
/// kill `sing-box.exe` by image name here — the subscription proxy core
/// uses the same binary name and must not be collateral damage. The
/// generated config file is removed by the owning [`TunHandle`].
#[cfg(windows)]
pub async fn cleanup() -> Result<()> {
    debug!("Windows TUN state is owned by the sing-box front-end process; nothing to clean up");
    Ok(())
}

/// Remove every piece of network state Duru VPN may have installed: the nft
/// table, ip rules in the reserved priority band, and the routing table.
/// Safe to call at any time; leftovers from a crashed engine are cleared too.
#[cfg(not(windows))]
pub async fn cleanup() -> Result<()> {
    let mut errors = Vec::new();

    // A previous installation may have crashed with its kill switch active.
    for table in [NFT_TABLE, "torbor"] {
        if let Err(err) = nft_run(&format!("delete table inet {table}\n")).await {
            debug!(error = %err, table, "nft table not removed (probably absent)");
        }
    }

    for family in ["-4", "-6"] {
        let label = if family == "-4" { "IPv4" } else { "IPv6" };
        match run_cmd("ip", &[family, "rule", "show"]).await {
            Ok(output) => {
                let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
                for line in output.lines() {
                    let Some((priority, _)) = line.split_once(':') else {
                        continue;
                    };
                    let Ok(priority) = priority.trim().parse::<u32>() else {
                        continue;
                    };
                    if (RULE_BAND_START..RULE_BAND_END).contains(&priority) {
                        *counts.entry(priority).or_default() += 1;
                    }
                }
                for (priority, count) in counts {
                    let value = priority.to_string();
                    for _ in 0..count {
                        if let Err(err) = run_cmd(
                            "ip",
                            &[family, "rule", "del", "priority", &value],
                        )
                        .await
                        {
                            debug!(error = %err, priority, "failed to delete an ip rule");
                        }
                    }
                }
            }
            Err(err) => errors.push(format!("could not list {label} rules: {err}")),
        }
        if let Err(err) = flush_table(family).await {
            debug!(error = %err, "failed to flush routing table");
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        bail!("{}", errors.join("; "))
    }
}

/// `duru-vpn recover` on Windows: there is no persistent state to remove
/// (see [`cleanup`]). If a crashed engine left the adapter behind, a
/// leftover sing-box front-end is still running; say so plainly instead
/// of killing processes by name.
#[cfg(windows)]
pub async fn recover() -> Result<()> {
    if !has_net_admin() {
        bail!("{}", admin_required_message());
    }
    cleanup().await?;
    println!(
        "No persistent Duru VPN network state exists on Windows: the TUN adapter, routes \
         and firewall rules belong to the sing-box front-end process and are removed when \
         it exits. If the adapter is still present, end the leftover sing-box.exe process \
         that was started with duru-tun-singbox.json (Task Manager), or restart Windows."
    );
    Ok(())
}

/// `duru-vpn recover`: remove leftover TUN state, e.g. after the engine was
/// killed with SIGKILL and the kill switch is still blocking the network.
#[cfg(not(windows))]
pub async fn recover() -> Result<()> {
    if !has_net_admin() {
        bail!(
            "`duru-vpn recover` requires CAP_NET_ADMIN: run it as root or grant the capability with `sudo setcap cap_net_admin=ep $(command -v duru-vpn)`"
        );
    }
    cleanup()
        .await
        .context("failed to clean up TUN network state")?;
    println!("Duru VPN network state cleared (nft table, ip rules and routing table).");
    Ok(())
}

/// On Windows the sing-box front-end installs routes itself; there is no
/// separate apply step.
#[cfg(windows)]
pub async fn apply(_cfg: &Config, _bypass: &[IpCidr]) -> Result<()> {
    bail!("Windows TUN routing is installed by the sing-box front-end, not apply()")
}

/// Install routing, policy rules and the nftables script for an existing TUN
/// device. Rolls back on any failure.
#[cfg(not(windows))]
pub async fn apply(cfg: &Config, bypass: &[IpCidr]) -> Result<()> {
    if !has_net_admin() {
        bail!("{}", admin_required_message());
    }
    if bypass.len() > RULE_BYPASS_LIMIT {
        bail!("too many bypass ranges (max {RULE_BYPASS_LIMIT})");
    }

    cleanup()
        .await
        .context("failed to clear stale TUN network state")?;

    match apply_inner(cfg, bypass).await {
        Ok(()) => Ok(()),
        Err(err) => {
            warn!(error = %err, "TUN network setup failed; rolling back");
            let _ = cleanup().await;
            Err(err)
        }
    }
}

#[cfg(not(windows))]
async fn apply_inner(cfg: &Config, bypass: &[IpCidr]) -> Result<()> {
    let tun = cfg.tun.name.as_str();

    // IPv4 defaults to the TUN; IPv6 has no route (fail fast, no leaks).
    flush_table("-4").await?;
    run_cmd(
        "ip",
        &["-4", "route", "add", "default", "dev", tun, "table", TABLE],
    )
    .await
    .with_context(|| format!("failed to route IPv4 through `{tun}`"))?;
    flush_table("-6").await?;
    run_cmd(
        "ip",
        &["-6", "route", "add", "unreachable", "default", "table", TABLE],
    )
    .await
    .context("failed to install the IPv6 fail-closed route")?;

    for (family, priority, spec) in rule_plan(bypass) {
        let priority = priority.to_string();
        let mut args = vec![family, "rule", "add", "priority", priority.as_str()];
        args.extend(spec.split_whitespace());
        run_cmd("ip", &args)
            .await
            .with_context(|| format!("failed to add ip rule `{spec}` ({family})"))?;
    }

    nft_run(&nft_script(cfg, bypass))
        .await
        .context("failed to install the nftables rules")?;
    Ok(())
}

#[cfg(not(windows))]
struct ForwarderTask(Option<tokio::task::JoinHandle<std::io::Result<usize>>>);

#[cfg(not(windows))]
impl ForwarderTask {
    fn new(handle: tokio::task::JoinHandle<std::io::Result<usize>>) -> Self {
        Self(Some(handle))
    }

    fn handle_mut(&mut self) -> &mut tokio::task::JoinHandle<std::io::Result<usize>> {
        self.0.as_mut().expect("forwarder task handle")
    }

    fn take(mut self) -> tokio::task::JoinHandle<std::io::Result<usize>> {
        self.0.take().expect("forwarder task handle")
    }
}

#[cfg(not(windows))]
impl Drop for ForwarderTask {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

/// Rolls back any partially installed network state if the `start` future is
/// dropped before it returns a handle.
#[cfg(not(windows))]
struct StartCleanupGuard {
    cancel: CancellationToken,
    armed: bool,
}

#[cfg(not(windows))]
impl Drop for StartCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.cancel.cancel();
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(async {
                let _ = cleanup().await;
            });
        }
    }
}

pub(super) fn parked(cfg: &Config) -> bool {
    cfg.parked_tun.as_ref().is_some_and(|slot| {
        slot.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    })
}

pub(super) fn take_parked(cfg: &Config) -> Option<TunHandle> {
    cfg.parked_tun.as_ref()?.lock().unwrap_or_else(|e| e.into_inner()).take()
}

// Session ownership outlives a network attempt. Keep the system routes and
// kill switch in place until the session owner explicitly stops the forwarder.
pub(super) async fn release(cfg: &Config, handle: TunHandle) {
    // Park only into an empty slot; never silently drop/kill an
    // existing parked front-end by overwriting it.
    let mut handle = Some(handle);
    if let Some(slot) = &cfg.parked_tun {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = handle.take();
        }
    }
    if let Some(handle) = handle {
        stop(handle).await;
    }
}

/// Start the TUN forwarder and apply the network configuration.
pub async fn start(
    cfg: &Config,
    socks_listen: SocketAddr,
    socks_password: Option<&str>,
) -> Result<TunHandle> {
    if !has_net_admin() {
        bail!("{}", admin_required_message());
    }
    super::status::set_phase(super::status::Phase::InstallingTun);
    if let Some(mut handle) = take_parked(cfg) {
        if !handle.is_finished()
            && handle.fingerprint == config_fingerprint(cfg, socks_listen, socks_password)
        {
            return Ok(handle);
        }
        if !handle.is_finished() {
            warn!("parked TUN front-end config changed; restarting it");
        }
        // A dead parked front-end (sing-box crash, adapter removed) must
        // not poison every later attempt: clean it up and start fresh.
        warn!("parked TUN front-end had stopped; starting a fresh one");
        stop(handle).await;
    }
    #[cfg(windows)]
    {
        start_windows(cfg, socks_listen, socks_password).await
    }
    #[cfg(not(windows))]
    {
        start_linux(cfg, socks_listen, socks_password).await
    }
}

/// Per-call bound for `netsh` probes. An unbounded netsh used to be
/// able to stretch the 15s adapter wait (and the pre-check) forever.
#[cfg(any(windows, test))]
const NETSH_TIMEOUT: Duration = Duration::from_secs(2);
/// Total bound for the Wintun adapter to appear, probe time included.
#[cfg(any(windows, test))]
const ADAPTER_WAIT: Duration = Duration::from_secs(15);
/// Total bound for auto_route/strict_route to show up in the route
/// table after the adapter exists (adapter != routes installed).
#[cfg(any(windows, test))]
const ROUTE_WAIT: Duration = Duration::from_secs(5);

/// Cache key for a passed `sing-box check`: the generated config with
/// SOCKS credentials stripped (so the persisted key hashes no secret)
/// plus the binary's size/mtime, so an upgraded sing-box re-checks.
/// `DefaultHasher` is not stable across Rust releases; a mismatch
/// after an app update just re-runs the check once.
#[cfg(any(windows, test))]
fn singbox_check_key(config: &Value, binary_len: u64, binary_mtime_secs: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut redacted = config.clone();
    if let Some(outbounds) = redacted.get_mut("outbounds").and_then(Value::as_array_mut) {
        for outbound in outbounds {
            if let Some(object) = outbound.as_object_mut() {
                object.remove("username");
                object.remove("password");
            }
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    redacted.to_string().hash(&mut hasher);
    binary_len.hash(&mut hasher);
    binary_mtime_secs.hash(&mut hasher);
    hasher.finish()
}

/// True when `netsh interface ipv4 show route` output shows a default
/// (or split-default `/1`) route via the TUN adapter. Pure so the
/// parsing is tested off-Windows; labels are localized, the prefix
/// and adapter name are not.
#[cfg(any(windows, test))]
fn route_table_has_tun_default(raw: &str, name: &str) -> bool {
    raw.lines().any(|line| {
        let line = line.trim_end();
        line.ends_with(name)
            && (line.contains("0.0.0.0/0") || line.contains("0.0.0.0/1"))
    })
}

/// Windows system tunnel: run the bundled sing-box core as a TUN
/// front-end forwarding into the engine's SOCKS listener. The child is
/// owned by the returned handle; stopping it removes the adapter,
/// routes and strict-route firewall rules with the process.
#[cfg(windows)]
async fn start_windows(
    cfg: &Config,
    socks_listen: SocketAddr,
    socks_password: Option<&str>,
) -> Result<TunHandle> {
    use std::sync::{Arc, Mutex};

    let binary = super::proxy::binary(crate::config::BackendKind::SingBox)
        .context("sing-box.exe is missing next to duru-vpn.exe; reinstall Duru VPN to use the Windows system tunnel")?;
    let bypass = effective_bypass(cfg)?;
    let config = singbox_tun_config(cfg, socks_listen, socks_password, &bypass);
    std::fs::create_dir_all(&cfg.paths.data_dir)
        .with_context(|| format!("failed to create {}", cfg.paths.data_dir.display()))?;
    let config_path = cfg.paths.data_dir.join("duru-tun-singbox.json");
    // The generated config can contain the SOCKS password; keep it private.
    super::psiphon::write_private(&config_path, &serde_json::to_vec_pretty(&config)?)
        .context("failed to write the sing-box TUN configuration")?;

    super::status::set_phase(super::status::Phase::InstallingTun);
    // Validate before touching the network so a generated-config problem
    // surfaces as a clear error instead of a half-installed tunnel.
    // An identical config already validated by this same binary (this
    // process, or a previous run via the persisted key beside the
    // config) skips the spawn: `check` is pure config validation and
    // used to cost up to 10s on every install/Resume.
    static CHECKED: Mutex<Option<u64>> = Mutex::new(None);
    let (binary_len, binary_mtime) = std::fs::metadata(&binary)
        .map(|meta| {
            (
                meta.len(),
                meta.modified()
                    .ok()
                    .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |age| age.as_secs()),
            )
        })
        .unwrap_or((0, 0));
    let check_key = singbox_check_key(&config, binary_len, binary_mtime);
    let check_stamp = config_path.with_extension("check");
    let check_cached = CHECKED.lock().is_ok_and(|guard| *guard == Some(check_key))
        || std::fs::read_to_string(&check_stamp)
            .is_ok_and(|text| text.trim() == format!("{check_key:016x}"));
    if check_cached {
        info!(check_ms = 0, "sing-box TUN config check skipped (identical config already validated)");
    } else {
        let check_started = Instant::now();
        let check = tokio::process::Command::new(&binary)
            .args(["check", "-c"])
            .arg(&config_path)
            .current_dir(&cfg.paths.data_dir)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        match tokio::time::timeout(Duration::from_secs(10), check).await {
            Ok(Ok(output)) if output.status.success() => {
                info!(
                    check_ms = check_started.elapsed().as_millis() as u64,
                    "sing-box TUN config check passed"
                );
                if let Ok(mut guard) = CHECKED.lock() {
                    *guard = Some(check_key);
                }
                let _ = super::psiphon::write_private(
                    &check_stamp,
                    format!("{check_key:016x}").as_bytes(),
                );
            }
            Ok(Ok(output)) => {
                let _ = std::fs::remove_file(&config_path);
                let _ = std::fs::remove_file(&check_stamp);
                bail!(
                    "sing-box rejected the TUN configuration: {}",
                    String::from_utf8_lossy(&output.stderr)
                        .trim()
                        .chars()
                        .take(500)
                        .collect::<String>()
                );
            }
            Ok(Err(err)) => {
                let _ = std::fs::remove_file(&config_path);
                return Err(err)
                    .context("failed to run sing-box.exe to check the TUN configuration");
            }
            Err(_) => {
                let _ = std::fs::remove_file(&config_path);
                bail!("timed out checking the sing-box TUN configuration");
            }
        }
    }

    if windows_interface_exists(&cfg.tun.name, NETSH_TIMEOUT).await {
        warn!(
            tun = %cfg.tun.name,
            "a TUN adapter with this name already exists (leftover front-end?); sing-box may fail to start"
        );
    }

    info!(
        tun = %cfg.tun.name,
        proxy = %connectable_addr(socks_listen),
        dns = cfg.tun.dns.as_str(),
        kill_switch = cfg.tun.kill_switch,
        bypass_ranges = bypass.len(),
        "starting Windows system tunnel (sing-box front-end)"
    );
    let mut command = tokio::process::Command::new(&binary);
    command
        .args(["run", "-c"])
        .arg(&config_path)
        .current_dir(&cfg.paths.data_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = ChildProcess::new(
        command
            .spawn()
            .with_context(|| format!("failed to start {}", binary.display()))?,
    );
    // Capture sing-box output into our log, bounded and redacted like
    // every other core; keep the last line for startup errors.
    let last_line = Arc::new(Mutex::new(None));
    if let Some(stdout) = child.take_stdout() {
        tokio::spawn(super::psiphon::capture_core_output(
            stdout,
            "sing-box-tun",
            last_line.clone(),
        ));
    }
    if let Some(stderr) = child.take_stderr() {
        tokio::spawn(super::psiphon::capture_core_output(
            stderr,
            "sing-box-tun",
            last_line.clone(),
        ));
    }

    // Wait for the Wintun adapter to appear (or the child to die
    // trying). The 15s bound includes each netsh probe's own time:
    // every probe gets at most the remaining budget (capped at 2s).
    let adapter_started = Instant::now();
    let deadline = adapter_started + ADAPTER_WAIT;
    loop {
        if child.is_finished() {
            // Give the capture tasks a moment to record the final line.
            tokio::time::sleep(Duration::from_millis(150)).await;
            let detail = super::psiphon::core_detail(&last_line);
            let _ = std::fs::remove_file(&config_path);
            bail!(
                "the sing-box TUN front-end exited during startup{detail}. \
                 System tunnel needs an elevated (administrator) process"
            );
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            child.stop().await;
            let _ = std::fs::remove_file(&config_path);
            bail!(
                "timed out waiting for TUN adapter `{}`{}",
                cfg.tun.name,
                super::psiphon::core_detail(&last_line)
            );
        }
        if windows_interface_exists(&cfg.tun.name, remaining.min(NETSH_TIMEOUT)).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250).min(remaining)).await;
    }
    info!(
        tun = %cfg.tun.name,
        adapter_wait_ms = adapter_started.elapsed().as_millis() as u64,
        "Wintun adapter appeared; waiting for routes to install"
    );

    // Adapter exists != routes installed: sing-box still has to apply
    // auto_route (and strict_route firewall rules) after creating the
    // adapter, and claiming "active" before that was both a hang
    // mystery and a brief unprotected window. Poll the route table
    // for a bounded 5s. Unconfirmed is a loud warning, not a failed
    // start: route-table rendering varies by Windows version/locale,
    // and the child + adapter are demonstrably alive.
    super::status::set_phase(super::status::Phase::InstallingRoutes);
    let route_started = Instant::now();
    let route_deadline = route_started + ROUTE_WAIT;
    let mut routes_confirmed = false;
    loop {
        if child.is_finished() {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let detail = super::psiphon::core_detail(&last_line);
            let _ = std::fs::remove_file(&config_path);
            bail!(
                "the sing-box TUN front-end exited while installing routes{detail}. \
                 System tunnel needs an elevated (administrator) process"
            );
        }
        let remaining = route_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        if windows_tun_route_installed(&cfg.tun.name, remaining.min(NETSH_TIMEOUT)).await {
            routes_confirmed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250).min(remaining)).await;
    }
    if routes_confirmed {
        info!(
            tun = %cfg.tun.name,
            route_wait_ms = route_started.elapsed().as_millis() as u64,
            strict_route = cfg.tun.kill_switch || cfg.tun.ip_leak_protection,
            "TUN default route confirmed in the Windows route table"
        );
    } else {
        warn!(
            tun = %cfg.tun.name,
            route_wait_ms = route_started.elapsed().as_millis() as u64,
            "could not confirm the TUN default route in the Windows route table; \
             continuing with the adapter up (sing-box may still be applying auto_route)"
        );
    }
    super::status::set_phase(super::status::Phase::SocksReady);

    info!(
        tun = %cfg.tun.name,
        "Windows system tunnel active: system traffic now goes through the engine"
    );
    Ok(TunHandle {
        name: cfg.tun.name.clone(),
        cancel: CancellationToken::new(),
        task: None,
        child: Some(child),
        config_path: Some(config_path),
        network_cleaned: false,
        fingerprint: config_fingerprint(cfg, socks_listen, socks_password),
    })
}

/// Run one hidden `netsh` probe, bounded by `budget` (kill-on-drop
/// reaps it on timeout). `None` on spawn failure or timeout.
#[cfg(windows)]
async fn netsh_output(args: &[&str], budget: Duration) -> Option<String> {
    let output = tokio::process::Command::new("netsh")
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output();
    match tokio::time::timeout(budget, output).await {
        Ok(Ok(output)) => Some(String::from_utf8_lossy(&output.stdout).into_owned()),
        _ => None,
    }
}

/// True when Windows knows an adapter with this name (`netsh` listing;
/// the adapter name itself is not localized).
#[cfg(windows)]
async fn windows_interface_exists(name: &str, budget: Duration) -> bool {
    netsh_output(&["interface", "show", "interface"], budget)
        .await
        .is_some_and(|raw| raw.lines().any(|line| line.trim_end().ends_with(name)))
}

/// True when the IPv4 route table shows the TUN default route.
#[cfg(windows)]
async fn windows_tun_route_installed(name: &str, budget: Duration) -> bool {
    netsh_output(&["interface", "ipv4", "show", "route"], budget)
        .await
        .is_some_and(|raw| route_table_has_tun_default(&raw, name))
}

#[cfg(not(windows))]
async fn start_linux(
    cfg: &Config,
    socks_listen: SocketAddr,
    socks_password: Option<&str>,
) -> Result<TunHandle> {
    let bypass = effective_bypass(cfg)?;
    let proxy_addr = connectable_addr(socks_listen);

    let mut args = Args::default();
    args.proxy = ProxyParameters {
        proxy_type: ProxyType::Socks5,
        addr: Some((proxy_addr.ip(), proxy_addr.port()).into()),
        credentials: socks_password
            .map(|password| UserKey::new(cfg.socks.username.clone(), password.to_owned())),
    };
    args.tun = Some(cfg.tun.name.clone());
    // Duru VPN installs routing, DNS and the kill switch itself.
    args.setup = false;
    args.dns = match cfg.tun.dns {
        TunDns::Virtual => ArgDns::Virtual,
        TunDns::OverTcp => ArgDns::OverTcp,
        TunDns::Direct => ArgDns::Direct,
    };
    args.dns_addr = cfg.tun.dns_addr;
    args.virtual_dns_pool = cfg.tun.parsed_pool()?;
    args.bypass = bypass.clone();
    args.mtu = cfg.tun.mtu;
    args.tcp_timeout = cfg.tun.tcp_timeout_s;
    args.max_sessions = cfg.tun.max_sessions;
    args.verbosity = match cfg.log.level.as_str() {
        "trace" => LevelFilter::Trace,
        "debug" => LevelFilter::Debug,
        "warn" => LevelFilter::Warn,
        "error" => LevelFilter::Error,
        "off" => LevelFilter::Off,
        _ => LevelFilter::Info,
    };

    info!(
        tun = %cfg.tun.name,
        proxy = %proxy_addr,
        dns = cfg.tun.dns.as_str(),
        "starting TUN forwarder"
    );
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let mtu = cfg.tun.mtu;
    let mut task = ForwarderTask::new(tokio::spawn(async move {
        tun2proxy::general_run_async(args, mtu, false, token).await
    }));
    let mut cleanup_guard = StartCleanupGuard {
        cancel: cancel.clone(),
        armed: false,
    };

    // Wait for the kernel to expose the interface created by tun2proxy.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if interface_exists(&cfg.tun.name).await {
            break;
        }
        if task.handle_mut().is_finished() {
            let detail = match task.handle_mut().await {
                Ok(Ok(_)) => "the forwarder exited before creating the interface".to_owned(),
                Ok(Err(err)) => err.to_string(),
                Err(err) => format!("the forwarder task failed: {err}"),
            };
            cancel.cancel();
            bail!("failed to create TUN device `{}`: {detail}", cfg.tun.name);
        }
        if Instant::now() >= deadline {
            cancel.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(2), task.handle_mut()).await;
            bail!("timed out waiting for TUN device `{}`", cfg.tun.name);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    if let Err(err) = configure_interface(cfg).await {
        cancel.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), task.handle_mut()).await;
        return Err(err).context("failed to configure the TUN interface");
    }

    // From here on network rules may be installed; arm rollback in case this
    // future is cancelled while `apply` is running.
    cleanup_guard.armed = true;
    if let Err(err) = apply(cfg, &bypass).await {
        // `apply` already rolled back its own partial state.
        cleanup_guard.armed = false;
        cancel.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), task.handle_mut()).await;
        return Err(err).context("failed to set up TUN routing");
    }
    cleanup_guard.armed = false;

    info!(
        tun = %cfg.tun.name,
        kill_switch = cfg.tun.kill_switch,
        bypass_ranges = bypass.len(),
        "TUN mode active: system TCP traffic now goes through Tor"
    );
    Ok(TunHandle {
        name: cfg.tun.name.clone(),
        cancel,
        task: Some(task.take()),
        child: None,
        config_path: None,
        network_cleaned: false,
        fingerprint: config_fingerprint(cfg, socks_listen, socks_password),
    })
}

/// Stop the forwarder and remove every routing/nftables change. On
/// Windows, stopping the sing-box child removes the adapter, routes and
/// firewall rules with the process.
pub async fn stop(mut handle: TunHandle) {
    let name = handle.name.clone();
    handle.cancel.cancel();
    if let Some(mut child) = handle.child.take() {
        child.stop().await;
        debug!(tun = %name, "sing-box TUN front-end stopped");
    }
    if let Some(path) = handle.config_path.take() {
        let _ = std::fs::remove_file(path);
    }
    if let Some(task) = handle.task.as_mut() {
        match tokio::time::timeout(Duration::from_secs(4), &mut *task).await {
            Ok(Ok(Ok(sessions))) => debug!(sessions, "TUN forwarder stopped"),
            Ok(Ok(Err(err))) => warn!(error = %err, "TUN forwarder exited with an error"),
            Ok(Err(err)) => warn!(error = %err, "TUN forwarder task failed"),
            Err(_) => {
                warn!("timed out waiting for the TUN forwarder to stop");
                task.abort();
            }
        }
        handle.task = None;
    }
    match cleanup().await {
        Ok(()) => info!(tun = %name, "TUN network state removed"),
        Err(err) => warn!(error = %err, "failed to remove TUN network state"),
    }
    handle.network_cleaned = true;
}

/// How many times a Resume retries starting the front-end before giving
/// up loudly. A just-stopped Wintun adapter can linger briefly, so the
/// first attempt after a fast Pause/Resume may legitimately fail.
const RESUME_START_ATTEMPTS: usize = 3;
/// Initial start gets one attempt: there is no just-stopped adapter to
/// race, and retrying the whole install (check + adapter wait + route
/// wait) three times turned a fast failure into a long silent hang.
/// The connectivity layer above decides whether to retry the session.
const INITIAL_START_ATTEMPTS: usize = 1;
const RESUME_START_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Owns the TUN front-end across desktop Pause transitions.
///
/// While paused the front-end is fully stopped — the Windows sing-box
/// child (adapter, `auto_route` routes and strict-route rules die with
/// it) or the Linux tun2proxy task plus its policy routes and nftables
/// kill switch — so the system routes direct and unprotected, exactly
/// as the user chose for Pause. The engine and its SOCKS listener stay
/// warm. On Resume the same front-end is started again with the same
/// configuration. An unexpected front-end exit while *not* paused, and
/// a Resume that cannot restart the front-end, are errors: silently
/// staying direct after Resume would leave the user unprotected while
/// believing otherwise.
///
/// Dropping the [`PausableTun::run`] future (Disconnect during a
/// transition) leaves the handle owned here; call
/// [`PausableTun::release`] to park or stop it. Disconnect therefore
/// always wins over Pause.
pub struct PausableTun {
    cfg: Config,
    socks_listen: SocketAddr,
    socks_password: Option<String>,
    tun_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<TunHandle>,
    state: tokio::sync::watch::Receiver<bool>,
}

impl PausableTun {
    pub fn new(
        cfg: Config,
        socks_listen: SocketAddr,
        socks_password: Option<String>,
        tun_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            cfg,
            socks_listen,
            socks_password,
            tun_active,
            handle: None,
            state: super::pause::receiver(),
        }
    }

    /// Start the front-end unless TUN is disabled or Pause is already
    /// engaged. Sites call this during startup (selecting on shutdown)
    /// so `ready`/status only publish once the tunnel state is settled.
    pub async fn start_initial(&mut self) -> Result<()> {
        if !self.cfg.tun.enabled {
            return Ok(());
        }
        let Self {
            cfg,
            socks_listen,
            socks_password,
            tun_active,
            handle,
            state,
        } = self;
        let listen = *socks_listen;
        pausable_start(
            handle,
            state,
            || start(cfg, listen, socks_password.as_deref()),
            INITIAL_START_ATTEMPTS,
            RESUME_START_RETRY_DELAY,
            |active| tun_active.store(active, std::sync::atomic::Ordering::Release),
        )
        .await
        .map(|_| ())
    }

    /// Drive Pause/Resume transitions until the front-end exits
    /// unexpectedly while resumed or a Resume restart fails. Never
    /// resolves while TUN is disabled, so sites can select on it
    /// unconditionally.
    pub async fn run(&mut self) -> Result<()> {
        if !self.cfg.tun.enabled {
            return std::future::pending().await;
        }
        let Self {
            cfg,
            socks_listen,
            socks_password,
            tun_active,
            handle,
            state,
        } = self;
        let listen = *socks_listen;
        pausable_loop(
            handle,
            state,
            || start(cfg, listen, socks_password.as_deref()),
            stop,
            |handle: &mut TunHandle| {
                Box::pin(handle.wait_for_exit())
                    as std::pin::Pin<
                        Box<
                            dyn std::future::Future<
                                    Output = std::result::Result<usize, String>,
                                > + Send
                                + '_,
                        >,
                    >
            },
            RESUME_START_ATTEMPTS,
            RESUME_START_RETRY_DELAY,
            |active| tun_active.store(active, std::sync::atomic::Ordering::Release),
        )
        .await
    }

    /// Park the front-end for the next engine attempt (connectivity
    /// reuse) or stop it, mirroring [`release`]. While paused there is
    /// no handle, so nothing is parked and the system stays direct.
    pub async fn release(mut self) {
        self.tun_active
            .store(false, std::sync::atomic::Ordering::Release);
        if let Some(handle) = self.handle.take() {
            release(&self.cfg, handle).await;
        }
    }
}

/// Start the front-end with bounded retries. Returns `false` when Pause
/// engaged before or during the start, in which case no front-end is
/// left running.
async fn pausable_start<H, S, SFut, A>(
    handle: &mut Option<H>,
    state: &tokio::sync::watch::Receiver<bool>,
    mut start: S,
    attempts: usize,
    retry_delay: Duration,
    mut on_active: A,
) -> Result<bool>
where
    S: FnMut() -> SFut,
    SFut: std::future::Future<Output = Result<H>>,
    A: FnMut(bool),
{
    let mut last_error = None;
    for attempt in 0..attempts.max(1) {
        if *state.borrow() {
            on_active(false);
            return Ok(false);
        }
        if attempt > 0 {
            tokio::time::sleep(retry_delay).await;
            if *state.borrow() {
                on_active(false);
                return Ok(false);
            }
        }
        // Pause during startup wins: dropping the start future rolls
        // back its partial network state (see StartCleanupGuard and the
        // Windows child's kill-on-drop).
        let started = tokio::select! {
            biased;
            _ = super::pause::wait_transition(state.clone(), false) => {
                on_active(false);
                return Ok(false);
            }
            started = start() => started,
        };
        match started {
            Ok(front_end) => {
                *handle = Some(front_end);
                on_active(true);
                return Ok(true);
            }
            Err(err) => {
                warn!(error = %err, attempt = attempt + 1, "TUN front-end start failed");
                if attempt + 1 < attempts.max(1) {
                    super::status::set_phase(super::status::Phase::Retrying);
                }
                last_error = Some(err);
            }
        }
    }
    on_active(false);
    Err(last_error
        .unwrap_or_else(|| anyhow!("the TUN front-end could not be started"))
        .context("failed to start the TUN front-end"))
}

/// The Pause/Resume state machine behind [`PausableTun::run`], generic
/// over the front-end operations so transitions are unit-testable
/// without touching the network.
#[allow(clippy::too_many_arguments)]
async fn pausable_loop<H, S, SFut, T, TFut, E, A>(
    handle: &mut Option<H>,
    state: &mut tokio::sync::watch::Receiver<bool>,
    mut start: S,
    mut stop: T,
    mut wait_exit: E,
    attempts: usize,
    retry_delay: Duration,
    mut on_active: A,
) -> Result<()>
where
    S: FnMut() -> SFut,
    SFut: std::future::Future<Output = Result<H>>,
    T: FnMut(H) -> TFut,
    TFut: std::future::Future<Output = ()>,
    E: for<'a> FnMut(
        &'a mut H,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = std::result::Result<usize, String>> + Send + 'a>,
    >,
    A: FnMut(bool),
{
    loop {
        if *state.borrow() {
            if let Some(front_end) = handle.take() {
                info!("desktop Pause: stopping the TUN front-end so the system goes direct");
                // Not cancellable by a quick Resume: letting the stop
                // finish keeps teardown and the next start serialized.
                stop(front_end).await;
                on_active(false);
            }
            super::pause::wait_transition(state.clone(), true).await;
            continue;
        }
        if handle.is_none() {
            info!("desktop Pause released: restarting the TUN front-end");
            if !pausable_start(handle, state, &mut start, attempts, retry_delay, &mut on_active)
                .await?
            {
                continue;
            }
        }
        let front_end = handle.as_mut().expect("front-end just started");
        tokio::select! {
            biased;
            // Pause wins over a simultaneous exit: the front-end is
            // being stopped on purpose either way.
            _ = super::pause::wait_transition(state.clone(), false) => continue,
            exit = wait_exit(front_end) => {
                on_active(false);
                return Err(match exit {
                    Ok(sessions) => anyhow!(
                        "the TUN forwarder stopped unexpectedly after {sessions} session(s)"
                    ),
                    Err(err) => anyhow!("the TUN forwarder failed: {err}"),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream, UdpSocket};

    fn tun_cfg() -> Config {
        let mut cfg = Config::default();
        cfg.tun.enabled = true;
        cfg.tun.name = "duru-test0".to_owned();
        cfg
    }

    #[tokio::test]
    async fn forwarder_exit_consumes_the_task_before_cleanup() {
        let mut handle = TunHandle {
            name: "test".to_owned(),
            cancel: CancellationToken::new(),
            task: Some(tokio::spawn(async { Ok(3) })),
            child: None,
            config_path: None,
            network_cleaned: true,
            fingerprint: 0,
        };
        assert_eq!(handle.wait_for_exit().await, Ok(3));
        assert!(handle.task.is_none());
    }

    #[test]
    fn rule_plan_orders_engine_dns_bypass_and_catch_all() {
        let mut cfg = tun_cfg();
        cfg.tun.bypass = vec!["203.0.113.0/24".into()];
        let bypass = effective_bypass(&cfg).unwrap();
        let rules = rule_plan(&bypass);

        let v4: Vec<_> = rules.iter().filter(|rule| rule.0 == "-4").collect();
        assert_eq!(v4[0].1, RULE_ENGINE);
        assert!(v4[0].2.contains("fwmark 0x7a01/0xffffffff lookup main"));
        assert_eq!(v4[1].1, RULE_DNS);
        assert!(v4[1].2.contains("fwmark 0x7a02/0xffffffff lookup 202"));
        assert!(v4.iter().any(|rule| rule.1 == RULE_DHCP
            && rule.2 == "fwmark 0x7a03/0xffffffff lookup main"));
        assert!(v4.iter().any(|rule| rule.2 == "to 203.0.113.0/24 lookup main"));
        assert!(v4.iter().any(|rule| rule.2 == "to 192.168.0.0/16 lookup main"));
        let last = v4.last().unwrap();
        assert_eq!(last.1, RULE_CATCH_ALL);
        assert_eq!(last.2, "lookup 202");
        // bypass rules must be evaluated before the catch-all
        for rule in v4.iter().filter(|rule| rule.2.starts_with("to ")) {
            assert!(rule.1 >= RULE_BYPASS_BASE && rule.1 < RULE_CATCH_ALL);
        }
        // IPv6 keeps the engine bypass but fails closed for everything else
        let v6: Vec<_> = rules.iter().filter(|rule| rule.0 == "-6").collect();
        assert!(v6.iter().any(|rule| rule.1 == RULE_ENGINE && rule.2.contains("lookup main")));
        assert!(v6.iter().any(|rule| rule.1 == RULE_CATCH_ALL && rule.2 == "lookup 202"));
    }

    #[test]
    fn nft_script_has_marks_and_kill_switch() {
        let cfg = tun_cfg();
        let bypass = effective_bypass(&cfg).unwrap();
        let script = nft_script(&cfg, &bypass);

        assert!(script.contains("table inet duru_vpn\n"));
        assert!(script.contains("chain route_marks {\n    type route hook output priority mangle"));
        assert!(script.contains("meta mark 0x7a01 accept"));
        assert!(script.contains("udp sport 68 udp dport 67 meta mark set 0x7a03"));
        assert!(script.contains("tcp dport 53 meta mark set 0x7a02"));
        assert!(script.contains("udp dport 53 meta mark set 0x7a02"));
        assert!(script.contains("chain killswitch {\n    type filter hook output priority filter"));
        assert!(script.contains("oifname \"duru-test0\" accept"));
        assert!(script.contains("ip daddr { 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16"));
        assert!(script.contains("counter drop"));

        let mut open = tun_cfg();
        open.tun.kill_switch = false;
        let script = nft_script(&open, &effective_bypass(&open).unwrap());
        assert!(!script.contains("chain killswitch"));
        assert!(!script.contains("counter drop"));
        assert!(script.contains("meta mark set 0x7a02"));

        let mut v6 = tun_cfg();
        v6.tun.bypass = vec!["2001:db8::/32".into()];
        let script = nft_script(&v6, &effective_bypass(&v6).unwrap());
        assert!(script.contains("ip6 daddr { 2001:db8::/32 } accept"));
    }

    #[test]
    fn privacy_rules_follow_dns_and_bypass_independently() {
        let mut cfg = tun_cfg();
        cfg.tun.bypass_enabled = false;
        cfg.tun.bypass = vec!["203.0.113.1".into()];
        cfg.tun.kill_switch = false;
        assert!(effective_bypass(&cfg).unwrap().is_empty());
        cfg.bridge_routes.push("192.0.2.1/32".to_owned());
        assert_eq!(effective_bypass(&cfg).unwrap(), vec!["192.0.2.1/32".parse::<IpCidr>().unwrap()]);
        let script = nft_script(&cfg, &[]);
        assert!(script.contains("chain leak_guard"));
        assert!(!script.contains("chain dns_service"));
        cfg.tun.dns = TunDns::OverTcp;
        cfg.tun.dns_addr = "9.9.9.9".parse().unwrap();
        cfg.tun.ip_leak_protection = false;
        let script = nft_script(&cfg, &[]);
        assert!(!script.contains("chain leak_guard"));
        assert!(script.contains("dnat ip to 9.9.9.9"));
        assert!(script.contains("ip daddr != 127.0.0.0/8"));
    }

    #[test]
    fn bypass_list_respects_lan_toggle_and_deduplicates() {
        let mut cfg = tun_cfg();
        cfg.tun.bypass = vec![
            "203.0.113.0/24".into(),
            "203.0.113.0/24".into(),
            "2001:db8::/32".into(),
        ];
        let texts: Vec<String> = effective_bypass(&cfg)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(texts.iter().filter(|t| *t == "203.0.113.0/24").count(), 1);
        assert!(texts.contains(&"203.0.113.0/24".to_owned()));
        assert!(texts.contains(&"2001:db8::/32".to_owned()));
        assert!(texts.contains(&"192.168.0.0/16".to_owned()));

        cfg.tun.bypass_lan = false;
        let texts: Vec<String> = effective_bypass(&cfg)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(!texts.iter().any(|t| t == "192.168.0.0/16"));
        assert!(texts.contains(&"203.0.113.0/24".to_owned()));
    }

    #[test]
    fn singbox_tun_config_exclude_mode_routes_system_through_socks() {
        let mut cfg = tun_cfg();
        cfg.tun.name = "duru0".to_owned();
        cfg.tun.mtu = 1400;
        cfg.tun.bypass_processes = vec!["firefox.exe".to_owned()];
        cfg.tun.bypass = vec!["203.0.113.0/24".into()];
        let bypass = effective_bypass(&cfg).unwrap();
        let config = singbox_tun_config(
            &cfg,
            "127.0.0.1:19050".parse().unwrap(),
            Some("secret"),
            &bypass,
        );

        let inbound = &config["inbounds"][0];
        assert_eq!(inbound["type"], "tun");
        assert_eq!(inbound["interface_name"], "duru0");
        assert_eq!(inbound["address"][0], "172.19.0.1/30");
        assert_eq!(inbound["address"][1], "fdfe:dcba:9876::1/126");
        assert_eq!(inbound["mtu"], 1400);
        assert_eq!(inbound["auto_route"], true);
        assert_eq!(inbound["strict_route"], true);
        let excluded = inbound["route_exclude_address"].as_array().unwrap();
        assert!(excluded.iter().any(|v| v == "192.168.0.0/16"));
        assert!(excluded.iter().any(|v| v == "203.0.113.0/24"));
        // Host routes keep an explicit prefix: sing-box decodes this list
        // with netip.ParsePrefix and rejects bare addresses, which used
        // to kill the Windows TUN front-end on the broadcast entry.
        assert!(excluded.iter().any(|v| v == "255.255.255.255/32"));
        assert!(
            excluded
                .iter()
                .all(|v| v.as_str().is_some_and(|text| text.contains('/'))),
            "every route_exclude_address entry needs a CIDR prefix: {excluded:?}"
        );

        assert_eq!(config["dns"]["servers"][0]["type"], "fakeip");
        assert_eq!(config["dns"]["servers"][0]["inet4_range"], "198.18.0.0/15");
        assert_eq!(config["dns"]["rules"][0]["query_type"][0], "A");
        assert_eq!(config["dns"]["rules"][0]["query_type"][1], "AAAA");
        assert_eq!(config["dns"]["rules"][0]["server"], "fakeip");
        // Non-A/AAAA queries are rejected, never leaked to local DNS.
        assert_eq!(config["dns"]["rules"][1]["action"], "reject");
        // Bootstrap resolver: engine/excluded domains re-resolve direct,
        // never through the TUN/system resolver (svchost DNS deadlock).
        assert_eq!(config["dns"]["rules"][0]["rewrite_ttl"], 1);
        assert_eq!(config["dns"]["final"], "bootstrap");
        let bootstrap = config["dns"]["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["tag"] == "bootstrap")
            .unwrap();
        assert_eq!(bootstrap["detour"], "direct");
        assert_eq!(config["route"]["default_domain_resolver"], "bootstrap");
        let direct_out = config["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["tag"] == "direct")
            .unwrap();
        assert_eq!(direct_out["domain_resolver"], "bootstrap");
        for name in ["webtunnel.exe", "snowflake.exe", "meek.exe", "lyrebird.exe"] {
            assert!(
                WINDOWS_ENGINE_PROCESSES.contains(&name),
                "{name} must bypass the TUN"
            );
        }

        let rules = config["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "sniff");
        // Engine + excluded processes direct, before DNS hijacking.
        let direct = rules[1]["process_name"].as_array().unwrap();
        for name in WINDOWS_ENGINE_PROCESSES {
            assert!(direct.iter().any(|v| v == name), "{name} must bypass");
        }
        assert!(direct.iter().any(|v| v == "firefox.exe"));
        assert_eq!(rules[1]["outbound"], "direct");
        assert_eq!(rules[2]["protocol"], "dns");
        assert_eq!(rules[2]["action"], "hijack-dns");
        assert!(rules.iter().any(|r| r["ip_is_private"] == true && r["outbound"] == "direct"));
        assert_eq!(config["route"]["final"], "proxy");

        let socks = &config["outbounds"][0];
        assert_eq!(socks["type"], "socks");
        assert_eq!(socks["server"], "127.0.0.1");
        assert_eq!(socks["server_port"], 19050);
        assert_eq!(socks["username"], cfg.socks.username);
        assert_eq!(socks["password"], "secret");
    }

    #[test]
    fn prefix_string_always_emits_a_cidr_prefix() {
        // Host routes: Display drops the prefix, sing-box needs it back.
        assert_eq!(
            prefix_string(&"255.255.255.255/32".parse::<IpCidr>().unwrap()),
            "255.255.255.255/32"
        );
        assert_eq!(
            prefix_string(&"203.0.113.7".parse::<IpCidr>().unwrap()),
            "203.0.113.7/32"
        );
        assert_eq!(
            prefix_string(&"2001:db8::1/128".parse::<IpCidr>().unwrap()),
            "2001:db8::1/128"
        );
        assert_eq!(
            prefix_string(&"2001:db8::2".parse::<IpCidr>().unwrap()),
            "2001:db8::2/128"
        );
        // Real ranges pass through untouched.
        assert_eq!(
            prefix_string(&"192.168.0.0/16".parse::<IpCidr>().unwrap()),
            "192.168.0.0/16"
        );
        assert_eq!(
            prefix_string(&"fd00::/8".parse::<IpCidr>().unwrap()),
            "fd00::/8"
        );
    }

    #[test]
    fn singbox_tun_config_only_mode_proxies_selected_processes() {
        let mut cfg = tun_cfg();
        cfg.tun.bypass_mode = AppBypassMode::Only;
        cfg.tun.bypass_processes = vec!["firefox.exe".to_owned(), "steam.exe".to_owned()];
        cfg.tun.kill_switch = false;
        cfg.tun.ip_leak_protection = false;
        let bypass = effective_bypass(&cfg).unwrap();
        let config = singbox_tun_config(&cfg, "0.0.0.0:19050".parse().unwrap(), None, &bypass);

        assert_eq!(config["inbounds"][0]["strict_route"], false);
        assert_eq!(config["route"]["final"], "direct");
        let rules = config["route"]["rules"].as_array().unwrap();
        // Engine processes still direct; selected ones are not in that list.
        let direct = rules[1]["process_name"].as_array().unwrap();
        assert!(direct.iter().any(|v| v == "lantern.exe"));
        assert!(!direct.iter().any(|v| v == "firefox.exe"));
        // All DNS is hijacked (queries come from svchost.exe, so a
        // process-keyed DNS rule could never match the selected app);
        // process rules then decide proxy vs direct per connection.
        assert!(rules.iter().any(|r| {
            r["protocol"] == "dns" && r["action"] == "hijack-dns" && r.get("process_name").is_none()
        }));
        assert!(!rules
            .iter()
            .any(|r| r["protocol"] == "dns" && r["outbound"] == "direct"));
        assert!(rules.iter().any(|r| {
            r["outbound"] == "proxy"
                && r["process_name"].as_array().is_some_and(|names| {
                    names.iter().any(|v| v == "steam.exe")
                })
        }));
        // Wildcard SOCKS listen is reached through loopback, no auth fields.
        assert_eq!(config["outbounds"][0]["server"], "127.0.0.1");
        assert!(config["outbounds"][0].get("username").is_none());
        assert!(config["outbounds"][0].get("password").is_none());

        // Disabled split routing or an empty selection means full tunnel,
        // never an accidental direct-everything only mode.
        cfg.tun.bypass_enabled = false;
        let config = singbox_tun_config(&cfg, "127.0.0.1:19050".parse().unwrap(), None, &bypass);
        assert_eq!(config["route"]["final"], "proxy");
        cfg.tun.bypass_enabled = true;
        cfg.tun.bypass_processes.clear();
        let config = singbox_tun_config(&cfg, "127.0.0.1:19050".parse().unwrap(), None, &bypass);
        assert_eq!(config["route"]["final"], "proxy");
    }

    #[test]
    fn singbox_tun_config_dns_modes() {
        // Windows always uses fake-IP + direct bootstrap resolver:
        // OverTcp deadlocked bootstrap (engine DNS arrives via
        // svchost and was sent into the not-yet-ready proxy) and
        // Direct leaked. The configured DNS address is honoured as
        // the bootstrap server.
        for mode in [TunDns::Virtual, TunDns::OverTcp, TunDns::Direct] {
            let mut cfg = tun_cfg();
            cfg.tun.dns = mode;
            cfg.tun.dns_addr = "9.9.9.9".parse().unwrap();
            let config = singbox_tun_config(&cfg, "127.0.0.1:19050".parse().unwrap(), None, &[]);
            assert_eq!(config["dns"]["servers"][0]["type"], "fakeip");
            let bootstrap = config["dns"]["servers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["tag"] == "bootstrap")
                .unwrap();
            assert_eq!(bootstrap["server"], "9.9.9.9");
            assert_eq!(bootstrap["detour"], "direct");
            assert_eq!(config["route"]["default_domain_resolver"], "bootstrap");
            // Explicit short per-query timeout (sing-box >= 1.14);
            // no fallback server exists in the schema for
            // domain_resolver, so none is emitted as a no-op.
            assert_eq!(config["dns"]["timeout"], "3s");
            assert_eq!(config["dns"]["final"], "bootstrap");
        }
    }

    #[test]
    fn singbox_check_key_ignores_credentials_but_tracks_config_and_binary() {
        let cfg = tun_cfg();
        let listen: SocketAddr = "127.0.0.1:19050".parse().unwrap();
        let with_secret = singbox_tun_config(&cfg, listen, Some("hunter2"), &[]);
        let other_secret = singbox_tun_config(&cfg, listen, Some("correct horse"), &[]);
        let no_secret = singbox_tun_config(&cfg, listen, None, &[]);
        // Credentials are stripped before hashing: the persisted key
        // must not be a hash of the SOCKS password.
        assert_eq!(
            singbox_check_key(&with_secret, 100, 7),
            singbox_check_key(&other_secret, 100, 7)
        );
        assert_eq!(
            singbox_check_key(&with_secret, 100, 7),
            singbox_check_key(&no_secret, 100, 7)
        );
        // A changed config or a replaced binary re-runs the check.
        let mut changed = cfg.clone();
        changed.tun.mtu += 1;
        let changed = singbox_tun_config(&changed, listen, None, &[]);
        assert_ne!(
            singbox_check_key(&no_secret, 100, 7),
            singbox_check_key(&changed, 100, 7)
        );
        assert_ne!(
            singbox_check_key(&no_secret, 100, 7),
            singbox_check_key(&no_secret, 101, 7)
        );
        assert_ne!(
            singbox_check_key(&no_secret, 100, 7),
            singbox_check_key(&no_secret, 100, 8)
        );
    }

    #[test]
    fn route_table_default_detection() {
        let raw = "\
Publish  Type      Met  Prefix                    Idx  Gateway/Interface Name\n\
No       Manual    0    0.0.0.0/0                 25   duru0\n\
No       Manual    25   0.0.0.0/0                 12   Wi-Fi\n\
No       Manual    0    192.168.1.0/24            12   Wi-Fi\n";
        assert!(route_table_has_tun_default(raw, "duru0"));
        assert!(!route_table_has_tun_default(raw, "duru1"));
        // Split-default form also counts; a mere subnet route does not.
        assert!(route_table_has_tun_default(
            "No Manual 0 0.0.0.0/1 25 duru0\n",
            "duru0"
        ));
        assert!(!route_table_has_tun_default(
            "No Manual 0 172.19.0.0/30 25 duru0\n",
            "duru0"
        ));
        assert_eq!(NETSH_TIMEOUT, Duration::from_secs(2));
        assert_eq!(ADAPTER_WAIT, Duration::from_secs(15));
        assert_eq!(INITIAL_START_ATTEMPTS, 1);
        assert_eq!(RESUME_START_ATTEMPTS, 3);
    }

    #[test]
    fn connectable_addr_uses_loopback_for_wildcards() {
        assert_eq!(
            connectable_addr("0.0.0.0:19050".parse().unwrap()).to_string(),
            "127.0.0.1:19050"
        );
        assert_eq!(
            connectable_addr("[::]:19050".parse().unwrap()).to_string(),
            "[::1]:19050"
        );
        assert_eq!(
            connectable_addr("127.0.0.1:9050".parse().unwrap()).to_string(),
            "127.0.0.1:9050"
        );
    }

    // ----------------------------------------------------------------------
    // Namespace test. It needs CAP_NET_ADMIN, a private network stack and a
    // sysfs mounted in that namespace:
    //
    //   unshare -Urnm bash -c 'mount -t sysfs sysfs /sys && cargo test tun::tests -- --ignored --test-threads=1'
    // ----------------------------------------------------------------------

    async fn spawn_echo() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    while let Ok(n) = stream.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if stream.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        addr
    }

    /// Minimal SOCKS5 CONNECT server that records the requested hostnames and
    /// relays every session to `echo_target`.
    async fn spawn_mock_socks(
        echo_target: SocketAddr,
        seen: Arc<Mutex<Vec<String>>>,
    ) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut greeting = [0u8; 2];
                    sock.read_exact(&mut greeting).await?;
                    let mut methods = vec![0u8; greeting[1] as usize];
                    sock.read_exact(&mut methods).await?;
                    sock.write_all(&[0x05, 0x00]).await?;

                    let mut request = [0u8; 4];
                    sock.read_exact(&mut request).await?;
                    if request[0] != 0x05 || request[1] != 0x01 {
                        return Ok::<(), std::io::Error>(());
                    }
                    let host = match request[3] {
                        0x01 => {
                            let mut raw = [0u8; 4];
                            sock.read_exact(&mut raw).await?;
                            Ipv4Addr::from(raw).to_string()
                        }
                        0x03 => {
                            let mut len = [0u8; 1];
                            sock.read_exact(&mut len).await?;
                            let mut name = vec![0u8; len[0] as usize];
                            sock.read_exact(&mut name).await?;
                            String::from_utf8_lossy(&name).into_owned()
                        }
                        0x04 => {
                            let mut raw = [0u8; 16];
                            sock.read_exact(&mut raw).await?;
                            Ipv6Addr::from(raw).to_string()
                        }
                        _ => return Ok(()),
                    };
                    let mut port = [0u8; 2];
                    sock.read_exact(&mut port).await?;
                    seen.lock().unwrap().push(host);

                    let mut upstream = TcpStream::connect(echo_target).await?;
                    let (ip, port) = match echo_target {
                        SocketAddr::V4(v4) => (v4.ip().octets(), v4.port()),
                        SocketAddr::V6(_) => return Ok(()),
                    };
                    sock.write_all(&[
                        0x05,
                        0x00,
                        0x00,
                        0x01,
                        ip[0],
                        ip[1],
                        ip[2],
                        ip[3],
                        (port >> 8) as u8,
                        port as u8,
                    ])
                    .await?;
                    let _ = tokio::io::copy_bidirectional(&mut sock, &mut upstream).await;
                    Ok::<(), std::io::Error>(())
                });
            }
        });
        addr
    }

    fn dns_query(name: &str) -> Vec<u8> {
        let mut packet = Vec::new();
        packet.extend_from_slice(&[0x12, 0x34, 0x01, 0x00]);
        packet.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
        for label in name.split('.') {
            packet.push(label.len() as u8);
            packet.extend_from_slice(label.as_bytes());
        }
        packet.push(0);
        packet.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);
        packet
    }

    fn skip_name(buf: &[u8], mut pos: usize) -> usize {
        loop {
            let len = buf[pos] as usize;
            if len == 0 {
                return pos + 1;
            }
            if len & 0xc0 == 0xc0 {
                return pos + 2;
            }
            pos += 1 + len;
        }
    }

    fn parse_a_record(buf: &[u8]) -> Option<Ipv4Addr> {
        if buf.len() < 12 {
            return None;
        }
        let questions = u16::from_be_bytes([buf[4], buf[5]]) as usize;
        let answers = u16::from_be_bytes([buf[6], buf[7]]) as usize;
        let mut pos = 12;
        for _ in 0..questions {
            pos = skip_name(buf, pos) + 4;
        }
        for _ in 0..answers {
            pos = skip_name(buf, pos);
            if pos + 10 > buf.len() {
                return None;
            }
            let rtype = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
            let rdlen = u16::from_be_bytes([buf[pos + 8], buf[pos + 9]]) as usize;
            pos += 10;
            if rtype == 1 && rdlen == 4 && pos + 4 <= buf.len() {
                return Some(Ipv4Addr::new(
                    buf[pos],
                    buf[pos + 1],
                    buf[pos + 2],
                    buf[pos + 3],
                ));
            }
            pos += rdlen;
        }
        None
    }

    fn read_counter(name: &str, counter: &str) -> u64 {
        std::fs::read_to_string(format!("/sys/class/net/{name}/statistics/{counter}"))
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap_or(0)
    }

    /// Point a static neighbour entry at `peer`'s MAC so test packets need no ARP.
    async fn static_neighbour(dev: &str, dst: &str, peer: &str) -> Result<()> {
        let mac = std::fs::read_to_string(format!("/sys/class/net/{peer}/address"))?;
        let mac = mac.trim().to_owned();
        run_cmd("ip", &["neigh", "replace", dst, "lladdr", &mac, "nud", "permanent", "dev", dev])
            .await?;
        Ok(())
    }

    async fn link_up(name: &str) -> Result<()> {
        run_cmd("ip", &["link", "set", name, "up"]).await?;
        Ok(())
    }

    fn set_sock_opt(fd: i32, level: libc::c_int, option: libc::c_int, value: &[u8]) -> std::io::Result<()> {
        let rc = unsafe {
            libc::setsockopt(
                fd,
                level,
                option,
                value.as_ptr().cast(),
                value.len() as libc::socklen_t,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "requires CAP_NET_ADMIN; run in private namespaces: unshare -Urnm bash -c 'mount -t sysfs sysfs /sys && cargo test tun::tests -- --ignored --test-threads=1'"]
    async fn tun_mode_routes_dns_tcp_bypass_and_kill_switch() {
        if !has_net_admin() {
            eprintln!("skipping: CAP_NET_ADMIN is unavailable");
            return;
        }
        run_cmd("ip", &["link", "set", "lo", "up"]).await.expect("lo up");

        let cfg = tun_cfg();

        // A "real" uplink with a default route in the main table: packets to
        // 192.0.2.2 must only leave through it when they are allowed.
        run_cmd("ip", &["link", "add", "tk0", "type", "veth", "peer", "name", "tk1"]).await.unwrap();
        run_cmd("ip", &["addr", "add", "192.0.2.1/24", "dev", "tk0"]).await.unwrap();
        link_up("tk0").await.unwrap();
        link_up("tk1").await.unwrap();
        static_neighbour("tk0", "192.0.2.2", "tk1").await.unwrap();
        run_cmd("ip", &["-6", "route", "add", "default", "dev", "tk0"]).await.unwrap();

        // A LAN link inside the bypass list (192.168.0.0/16).
        run_cmd("ip", &["link", "add", "tb0", "type", "veth", "peer", "name", "tb1"]).await.unwrap();
        run_cmd("ip", &["addr", "add", "192.168.77.1/24", "dev", "tb0"]).await.unwrap();
        link_up("tb0").await.unwrap();
        link_up("tb1").await.unwrap();
        static_neighbour("tb0", "192.168.77.2", "tb1").await.unwrap();

        let seen = Arc::new(Mutex::new(Vec::new()));
        let echo = spawn_echo().await;
        let socks = spawn_mock_socks(echo, seen.clone()).await;

        let handle = start(&cfg, socks, None).await.expect("TUN start");
        assert_eq!(handle.name, "duru-test0");

        // 1. Fake-IP DNS: the query to 8.8.8.8 is marked and follows the TUN.
        let udp = UdpSocket::bind("0.0.0.0:0").await.unwrap();
        udp.send_to(&dns_query("example.test"), "8.8.8.8:53").await.unwrap();
        let mut buf = [0u8; 512];
        let (len, from) = tokio::time::timeout(Duration::from_secs(8), udp.recv_from(&mut buf))
            .await
            .expect("DNS answer timed out")
            .unwrap();
        assert_eq!(from, "8.8.8.8:53".parse::<SocketAddr>().unwrap());
        let fake_ip = parse_a_record(&buf[..len]).expect("A record in virtual DNS answer");
        let octets = fake_ip.octets();
        assert_eq!(&octets[..2], &[198, 18], "fake IP {fake_ip} outside 198.18.0.0/15");

        // 2. TCP to the fake IP is mapped back to the hostname for Tor.
        let mut tcp = tokio::time::timeout(
            Duration::from_secs(10),
            TcpStream::connect((fake_ip, 80)),
        )
        .await
        .expect("connect through TUN timed out")
        .expect("connect through TUN failed");
        tcp.write_all(b"ping").await.unwrap();
        let mut reply = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(10), tcp.read_exact(&mut reply))
            .await
            .expect("echo through TUN timed out")
            .unwrap();
        assert_eq!(&reply, b"ping");
        assert_eq!(seen.lock().unwrap().as_slice(), &["example.test".to_owned()]);

        // 3. LAN bypass: an unmarked datagram to the private range leaves via tb0.
        let before = read_counter("tb0", "tx_packets");
        let udp = UdpSocket::bind("0.0.0.0:0").await.unwrap();
        udp.send_to(b"lan", "192.168.77.2:9").await.unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(
            read_counter("tb0", "tx_packets") >= before + 1,
            "bypassed packet did not leave through the LAN link"
        );

        // 4. Engine traffic (SO_MARK=ENGINE_MARK) bypasses the tunnel and is
        //    allowed by the kill switch.
        let before = read_counter("tk0", "tx_packets");
        let raw = tokio::net::UdpSocket::bind("0.0.0.0:0").await.unwrap();
        let mark = ENGINE_MARK as libc::c_int;
        set_sock_opt(
            std::os::fd::AsRawFd::as_raw_fd(&raw),
            libc::SOL_SOCKET,
            libc::SO_MARK,
            &mark.to_ne_bytes(),
        )
        .expect("SO_MARK");
        raw.send_to(b"engine", "192.0.2.2:9").await.unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(
            read_counter("tk0", "tx_packets") >= before + 1,
            "marked engine packet did not leave directly"
        );

        // 5. Kill switch: a route that would send an unmarked packet out the
        //    uplink (simulated with an explicit rule) is dropped by nftables.
        run_cmd(
            "ip",
            &["-4", "rule", "add", "priority", "20050", "to", "192.0.2.2", "lookup", "main"],
        )
        .await
        .unwrap();
        let before = read_counter("tk0", "tx_packets");
        let raw = tokio::net::UdpSocket::bind("0.0.0.0:0").await.unwrap();
        // An nftables drop in the output hook surfaces as EPERM on send().
        match raw.send_to(b"leak", "192.0.2.2:9").await {
            Ok(_) => {}
            Err(err) => assert_eq!(
                err.raw_os_error(),
                Some(libc::EPERM),
                "unexpected error from the kill switch: {err}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(
            read_counter("tk0", "tx_packets"),
            before,
            "unmarked packet escaped the kill switch"
        );

        // 6. IPv6 fails fast even though the main table has a default route.
        let v6 = run_cmd("ip", &["-6", "route", "get", "2001:db8::1"]).await;
        assert!(v6.is_err(), "IPv6 route lookup unexpectedly succeeded: {v6:?}");

        // 7. Teardown removes rules, routes and the nft table.
        stop(handle).await;
        let rules = run_cmd("ip", &["-4", "rule", "show"]).await.unwrap();
        assert!(!rules.lines().any(|line| {
            line.split_once(':')
                .and_then(|(p, _)| p.trim().parse::<u32>().ok())
                .is_some_and(|p| (RULE_BAND_START..RULE_BAND_END).contains(&p))
        }), "rules left behind: {rules}");
        assert!(!interface_exists("duru-test0").await, "TUN device survived teardown");
        assert!(run_cmd("nft", &["list", "table", "inet", "duru_vpn"]).await.is_err());

        // 8. With the kill switch disabled the same routed packet is allowed.
        let mut open = cfg.clone();
        open.tun.kill_switch = false;
        let handle = start(&open, socks, None).await.expect("TUN restart");
        run_cmd(
            "ip",
            &["-4", "rule", "add", "priority", "20050", "to", "192.0.2.2", "lookup", "main"],
        )
        .await
        .unwrap();
        let before = read_counter("tk0", "tx_packets");
        let raw = tokio::net::UdpSocket::bind("0.0.0.0:0").await.unwrap();
        raw.send_to(b"open", "192.0.2.2:9").await.unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(
            read_counter("tk0", "tx_packets") >= before + 1,
            "without the kill switch the routed packet should leave"
        );
        stop(handle).await;
    }

    // --- PausableTun state machine (fake front-end, no network) ---

    struct FakeFrontEnd {
        exit: tokio::sync::oneshot::Receiver<std::result::Result<usize, String>>,
    }

    #[derive(Default)]
    struct FakeOps {
        starts: usize,
        stops: usize,
        active: Vec<bool>,
        fail_starts: usize,
        exits: Vec<tokio::sync::oneshot::Sender<std::result::Result<usize, String>>>,
    }

    fn fake_loop(
        state: tokio::sync::watch::Receiver<bool>,
        ops: Arc<Mutex<FakeOps>>,
    ) -> tokio::task::JoinHandle<(Result<()>, Option<FakeFrontEnd>)> {
        tokio::spawn(async move {
            let mut handle: Option<FakeFrontEnd> = None;
            let mut state = state;
            let start_ops = ops.clone();
            let stop_ops = ops.clone();
            let active_ops = ops.clone();
            let result = pausable_loop(
                &mut handle,
                &mut state,
                move || {
                    let ops = start_ops.clone();
                    async move {
                        let mut ops = ops.lock().unwrap();
                        ops.starts += 1;
                        if ops.fail_starts > 0 {
                            ops.fail_starts -= 1;
                            return Err(anyhow!("fake start failure"));
                        }
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        ops.exits.push(tx);
                        Ok(FakeFrontEnd { exit: rx })
                    }
                },
                move |_front_end: FakeFrontEnd| {
                    let ops = stop_ops.clone();
                    async move {
                        ops.lock().unwrap().stops += 1;
                    }
                },
                |front_end: &mut FakeFrontEnd| {
                    Box::pin(async move {
                        match (&mut front_end.exit).await {
                            Ok(result) => result,
                            Err(_) => std::future::pending().await,
                        }
                    }) as std::pin::Pin<
                        Box<
                            dyn std::future::Future<
                                    Output = std::result::Result<usize, String>,
                                > + Send
                                + '_,
                        >,
                    >
                },
                3,
                Duration::from_millis(1),
                move |active| active_ops.lock().unwrap().active.push(active),
            )
            .await;
            (result, handle)
        })
    }

    async fn wait_until(mut condition: impl FnMut() -> bool, what: &str) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    #[tokio::test]
    async fn pausable_tun_stops_on_pause_and_restarts_on_resume() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let ops = Arc::new(Mutex::new(FakeOps::default()));
        let task = fake_loop(rx, ops.clone());

        wait_until(|| ops.lock().unwrap().starts == 1, "initial start").await;
        tx.send_replace(true);
        wait_until(|| ops.lock().unwrap().stops == 1, "pause stop").await;
        // Still paused: no restart.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(ops.lock().unwrap().starts, 1);

        tx.send_replace(false);
        wait_until(|| ops.lock().unwrap().starts == 2, "resume restart").await;

        // A second cycle behaves the same.
        tx.send_replace(true);
        wait_until(|| ops.lock().unwrap().stops == 2, "second pause stop").await;
        tx.send_replace(false);
        wait_until(|| ops.lock().unwrap().starts == 3, "second resume").await;

        assert_eq!(
            ops.lock().unwrap().active,
            [true, false, true, false, true],
            "tun_active must track the front-end"
        );
        task.abort();
    }

    #[tokio::test]
    async fn pausable_tun_started_while_paused_stays_down_until_resume() {
        let (tx, rx) = tokio::sync::watch::channel(true);
        let ops = Arc::new(Mutex::new(FakeOps::default()));
        let task = fake_loop(rx, ops.clone());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(ops.lock().unwrap().starts, 0, "paused start must not bring TUN up");
        tx.send_replace(false);
        wait_until(|| ops.lock().unwrap().starts == 1, "resume start").await;
        task.abort();
    }

    #[tokio::test]
    async fn pausable_tun_unexpected_exit_while_resumed_is_an_error() {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let ops = Arc::new(Mutex::new(FakeOps::default()));
        let task = fake_loop(rx, ops.clone());
        wait_until(|| ops.lock().unwrap().starts == 1, "initial start").await;
        let exit = ops.lock().unwrap().exits.pop().unwrap();
        exit.send(Err("boom".to_owned())).unwrap();
        let (result, _handle) = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("loop did not return on unexpected exit")
            .unwrap();
        let err = result.expect_err("unexpected exit must be an error");
        assert!(err.to_string().contains("boom"), "{err}");
        assert_eq!(ops.lock().unwrap().active.last(), Some(&false));
    }

    #[tokio::test]
    async fn pausable_tun_resume_start_failure_is_an_error_after_retries() {
        let (tx, rx) = tokio::sync::watch::channel(true);
        let ops = Arc::new(Mutex::new(FakeOps {
            fail_starts: 99,
            ..Default::default()
        }));
        let task = fake_loop(rx, ops.clone());
        tx.send_replace(false);
        let (result, handle) = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("loop did not return on resume failure")
            .unwrap();
        assert!(result.is_err(), "failed resume must not silently stay direct");
        assert!(handle.is_none());
        assert_eq!(ops.lock().unwrap().starts, 3, "bounded retries");
    }
}
