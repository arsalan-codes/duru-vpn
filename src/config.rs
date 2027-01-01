use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use tproxy_config::IpCidr;

/// Private ranges routed directly when `tun.bypass_lan` is on.
pub const LAN_BYPASS_V4: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "224.0.0.0/4",
    "255.255.255.255/32",
];

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub tor: TorConfig,
    pub paths: Paths,
    pub socks: SocksConfig,
    pub share: ShareConfig,
    pub status: StatusConfig,
    pub log: LogConfig,
    pub tun: TunConfig,
    pub bridges: BridgesConfig,
    pub engine: EngineConfig,
    #[serde(skip)]
    pub(crate) upstream: Option<SocketAddr>,
    /// Runtime-only endpoints needed by pluggable transports.
    #[serde(skip)]
    pub(crate) bridge_routes: Vec<String>,
    #[serde(skip)]
    pub(crate) mark_chain_entry: bool,
    #[serde(skip)]
    pub(crate) profile_root: Option<PathBuf>,
    #[serde(skip)]
    pub(crate) auto_select_servers: bool,
    #[serde(skip)]
    pub(crate) auto_route: Option<String>,
    /// Session-local forwarder, retained during an offline pause.
    #[serde(skip)]
    pub(crate) parked_tun: Option<std::sync::Arc<std::sync::Mutex<Option<crate::engine::tun::TunHandle>>>>,
}

// `Config` is moved into spawned engine tasks on every platform, so it
// must stay `Send + Sync`. A raw-pointer Windows job handle inside the
// parked TUN handle once broke this on Windows only (CI caught it, a
// Linux check could not); keep the guard where the field lives.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Config>();
};

impl Config {
    /// Desktop Pause flag file. The UI creates it to pause (fail-closed)
    /// and removes it to resume; see `engine::pause`. Defaults to
    /// `pause.flag` next to the status file so the UI only needs the
    /// status path it already knows.
    pub fn pause_file_path(&self) -> PathBuf {
        if let Some(path) = &self.status.pause_file {
            return path.clone();
        }
        match self.status.path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join("pause.flag"),
            _ => PathBuf::from("pause.flag"),
        }
    }

    /// Return a copy with credentials masked for printing to a terminal or log.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if copy.socks.password.is_some() {
            copy.socks.password = Some("<redacted>".to_owned());
        }
        if !copy.share.password.is_empty() {
            copy.share.password = "<redacted>".to_owned();
        }
        copy
    }
}

/// Which tunnel engine Duru VPN runs. `tor` is the built-in Arti front-end;
/// `aether` runs the bundled Aether engine (Cloudflare WARP MASQUE/WireGuard,
/// optionally chained with Tor).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    #[default]
    Tor,
    Auto,
    Aether,
    Psiphon,
    Xray,
    SingBox,
    Subscription,
    Lantern,
    Proton,
    /// DNS tunnel sidecars for networks where only DNS still works.
    DnsTunnel,
    Chain,
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tor => "tor",
            Self::Auto => "auto",
            Self::Aether => "aether",
            Self::Psiphon => "psiphon",
            Self::Xray => "xray",
            Self::Lantern => "lantern",
            Self::Subscription => "subscription",
            Self::SingBox => "sing-box",
            Self::Proton => "proton",
            Self::DnsTunnel => "dns-tunnel",
            Self::Chain => "chain",
        }
    }
}

/// DNS tunnel provider behind [`BackendKind::DnsTunnel`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DnsProvider {
    /// MasterDnsVPN client (compatible with MasterDNS/StormDNS-lineage servers).
    #[default]
    #[serde(rename = "masterdns")]
    MasterDns,
    /// StormDNS client (MasterDnsVPN fork with separate resolver policy).
    #[serde(rename = "stormdns")]
    StormDns,
    /// Classic dnstt client (DNS over UDP/DoT/DoH).
    #[serde(rename = "dnstt")]
    Dnstt,
    /// VayDNS client (modern dnstt fork with multi-resolver support).
    #[serde(rename = "vaydns")]
    VayDns,
    /// Lantern Soar multipath DNS tunnel (authenticated resolver discovery).
    #[serde(rename = "soar")]
    Soar,
}

impl DnsProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MasterDns => "masterdns",
            Self::StormDns => "stormdns",
            Self::Dnstt => "dnstt",
            Self::VayDns => "vaydns",
            Self::Soar => "soar",
        }
    }
}

/// Route taken when the Aether engine is selected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AetherMode {
    /// phone -> WARP -> internet
    #[default]
    Aether,
    /// phone -> WARP -> Tor -> internet
    AetherTor,
    /// phone -> Tor -> WARP -> internet
    TorAether,
}

impl AetherMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Aether => "aether",
            Self::AetherTor => "aether-tor",
            Self::TorAether => "tor-aether",
        }
    }

    pub fn uses_tor(self) -> bool {
        matches!(self, Self::AetherTor | Self::TorAether)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AetherProtocol {
    #[default]
    Masque,
    Wg,
    Gool,
    Mim,
}

impl AetherProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Masque => "masque",
            Self::Wg => "wg",
            Self::Gool => "gool",
            Self::Mim => "mim",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AetherScan {
    Turbo,
    #[default]
    Balanced,
    Thorough,
    Verified,
    Ironclad,
}

impl AetherScan {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Turbo => "turbo",
            Self::Balanced => "balanced",
            Self::Thorough => "thorough",
            Self::Verified => "verified",
            Self::Ironclad => "ironclad",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AetherIp {
    #[default]
    V4,
    V6,
    Dual,
}

impl AetherIp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V4 => "v4",
            Self::V6 => "v6",
            Self::Dual => "dual",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AetherNoize {
    /// Let the engine pick its protocol-specific default.
    #[default]
    Default,
    Off,
    Light,
    Firewall,
    Balanced,
    Gfw,
    Aggressive,
}

impl AetherNoize {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::Light => "light",
            Self::Firewall => "firewall",
            Self::Balanced => "balanced",
            Self::Gfw => "gfw",
            Self::Aggressive => "aggressive",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EngineConfig {
    pub backend: BackendKind,
    pub chain: Vec<BackendKind>,
    pub proton_profile: Option<PathBuf>,
    pub aether_mode: AetherMode,
    pub aether_protocol: AetherProtocol,
    pub aether_scan: AetherScan,
    pub aether_ip: AetherIp,
    pub aether_noize: AetherNoize,
    /// Prefer MASQUE over HTTP/2 (TCP) instead of HTTP/3 (QUIC).
    pub aether_h2: bool,
    /// Fragment the TLS ClientHello on the HTTP/2 transport and WARP API calls.
    pub aether_fragment: bool,
    /// Reuse the last known-good gateway instead of rescanning.
    pub aether_quick_reconnect: bool,
    /// Pin one MASQUE/WireGuard gateway (`ip:port`), skipping the scan.
    pub aether_peer: Option<String>,
    /// Exit-country policy, e.g. `!IR,RU` or `DE,SE` (empty = off).
    pub aether_exit_loc: Option<String>,
    /// Override the Aether engine binary path (sidecar on desktop, `libaether.so` on Android).
    pub aether_binary: Option<PathBuf>,
    /// Trusted provider profile. By default Duru VPN uses data_dir/psiphon-profile.json.
    pub psiphon_profile: Option<PathBuf>,
    pub psiphon_region: String,
    pub psiphon_protocol: String,
    pub psiphon_aggressive: bool,
    /// Optional override for the Duru VPN Psiphon sidecar.
    pub psiphon_binary: Option<PathBuf>,
    /// Preferred Lantern exit country (ISO 3166-1 alpha-2, e.g. "DE").
    /// Empty/absent means Smart Location. Lantern decides which
    /// countries an account is offered, so an unavailable choice
    /// falls back to Smart Location at connect time.
    pub lantern_country: Option<String>,
    /// DNS tunnel provider when `backend = "dns-tunnel"`.
    pub dns_provider: DnsProvider,
    /// Tunnel domain delegated to the DNS tunnel server.
    pub dns_domain: String,
    /// Server public key: hex for DNSTT/VayDNS, base64 Ed25519 for Soar.
    pub dns_pubkey: String,
    /// Resolver list (newline/comma separated). MasterDNS/StormDNS/Soar take
    /// IP or IP:port; DNSTT/VayDNS take UDP/DoT/DoH resolver specs.
    pub dns_resolvers: String,
    /// MasterDNS/StormDNS payload encryption method.
    pub dns_encryption: String,
    /// MasterDNS/StormDNS shared encryption key.
    pub dns_key: String,
    /// Soar TCP/53 mode: auto, on, only or off.
    pub dns_transport: String,
    /// Soar resolver discovery.
    pub dns_discovery: bool,
    /// Soar discovery country (two-letter code, optional).
    pub dns_country: Option<String>,
    /// Optional override for the DNS tunnel client sidecar.
    pub dns_binary: Option<PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            backend: BackendKind::Tor,
            chain: Vec::new(),
            proton_profile: None,
            aether_mode: AetherMode::Aether,
            aether_protocol: AetherProtocol::Masque,
            aether_scan: AetherScan::Balanced,
            aether_ip: AetherIp::V4,
            aether_noize: AetherNoize::Default,
            aether_h2: false,
            aether_fragment: false,
            aether_quick_reconnect: true,
            aether_peer: None,
            aether_exit_loc: None,
            aether_binary: None,
            psiphon_profile: None,
            psiphon_region: String::new(),
            psiphon_protocol: "auto".into(),
            psiphon_aggressive: false,
            psiphon_binary: None,
            lantern_country: None,
            dns_provider: DnsProvider::MasterDns,
            dns_domain: String::new(),
            dns_pubkey: String::new(),
            dns_resolvers: String::new(),
            dns_encryption: "chacha20".into(),
            dns_key: String::new(),
            dns_transport: "auto".into(),
            dns_discovery: false,
            dns_country: None,
            dns_binary: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TorConfig {
    /// Number of independent circuit lanes. 1 = share circuits (fastest warmup).
    pub lanes: usize,
    /// Reply to the app before the Tor stream is confirmed.
    pub connect_mode: ConnectMode,
    /// Timeout for a single stream attempt, in seconds.
    pub connect_timeout_s: u64,
    /// How many streams to attempt before giving up.
    pub connect_attempts: usize,
    /// Arti's total circuit request timeout, in seconds.
    pub request_timeout_s: u64,
    /// Arti's circuit request retry budget.
    pub request_max_retries: u32,
    /// Build a circuit per lane at startup.
    pub prewarm: bool,
    /// host:port used to warm each lane.
    pub prewarm_target: String,
    /// Optional ISO 3166-1 alpha-2 exit country (for example "NL").
    pub exit_country: Option<String>,
    /// User-supplied bridge lines ("Bridge obfs4 ..." etc.). Combined with
    /// the built-in Tor Browser bridges when `bridges.include_builtin` is on.
    pub bridges: Vec<String>,
}

impl Default for TorConfig {
    fn default() -> Self {
        Self {
            lanes: 4,
            connect_mode: ConnectMode::Optimistic,
            connect_timeout_s: 20,
            connect_attempts: 2,
            request_timeout_s: 20,
            request_max_retries: 3,
            prewarm: true,
            prewarm_target: "example.com:443".to_owned(),
            exit_country: None,
            bridges: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectMode {
    /// Complete the local TCP handshake immediately; connect to Tor in the
    /// background. The app's first bytes wait in the kernel buffer.
    #[default]
    Optimistic,
    /// Wait for the Tor stream to be confirmed before replying to the app.
    Strict,
}

impl ConnectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Optimistic => "optimistic",
            Self::Strict => "strict",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// Persistent state (Arti guards, consensus cache).
    pub data_dir: PathBuf,
    /// Disposable cache.
    pub cache_dir: PathBuf,
}

/// New installations use the Duru name. Never move or merge a user's
/// credentials, Arti guard state or selected paths during an upgrade.
fn app_path(root: &Path, relative: &str) -> PathBuf {
    let current = root.join("duru-vpn").join(relative);
    let previous = root.join("torbor").join(relative);
    if !current.exists() && previous.exists() { previous } else { current }
}

pub fn default_config_path(root: &Path) -> PathBuf {
    app_path(root, "config.toml")
}

#[test]
fn config_uses_existing_installation_before_creating_a_new_file() {
    let root = std::env::temp_dir().join(format!("duru-path-{}", std::process::id()));
    let old = root.join("torbor/config.toml");
    let new = root.join("duru-vpn/config.toml");
    assert_eq!(default_config_path(&root), new);
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "old").unwrap();
    assert_eq!(default_config_path(&root), old);
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::write(&new, "new").unwrap();
    assert_eq!(default_config_path(&root), new);
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
    std::fs::remove_dir_all(root).unwrap();
}

impl Default for Paths {
    fn default() -> Self {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".local/share"));
        let cache_home = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".cache"));
        Self {
            data_dir: app_path(&data_home, ""),
            cache_dir: app_path(&cache_home, ""),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SocksConfig {
    /// Address the SOCKS5 listener binds to. Loopback by default.
    pub listen: SocketAddr,
    pub username: String,
    /// Require username/password auth with this password.
    pub password: Option<String>,
    /// Read the password from this file instead (trailing whitespace trimmed).
    pub password_file: Option<PathBuf>,
    /// Allow binding to a non-loopback address. Off by default.
    pub allow_non_loopback: bool,
}

impl Default for SocksConfig {
    fn default() -> Self {
        Self {
            listen: "127.0.0.1:19050".parse().expect("valid default address"),
            username: "duru-vpn".to_owned(),
            password: None,
            password_file: None,
            allow_non_loopback: false,
        }
    }
}

impl SocksConfig {
    pub fn resolve_password(&self) -> Result<Option<String>> {
        if let Some(path) = &self.password_file {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            let password = raw.trim().to_owned();
            if password.is_empty() {
                bail!("password file {} is empty", path.display());
            }
            return Ok(Some(password));
        }
        Ok(self.password.clone())
    }
}

/// Pair & Share: an authenticated mixed HTTP/SOCKS5 proxy for nearby devices
/// on the same Wi-Fi or hotspot. It relays through the local loopback SOCKS
/// listener of the active engine, so shared clients use the same VPN route and
/// never fall back to a direct connection.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShareConfig {
    /// Start the local sharing proxy while the engine is connected.
    pub enabled: bool,
    /// LAN listening port for both HTTP CONNECT and SOCKS5.
    pub port: u16,
    pub username: String,
    /// Pairing code required by nearby devices. Generated by the app.
    pub password: String,
}

impl Default for ShareConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 19051,
            username: "duru".to_owned(),
            password: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatusConfig {
    pub path: PathBuf,
    /// How often the engine refreshes the status file.
    pub interval_s: u64,
    /// Desktop Pause flag file override. When unset, `pause.flag` next to
    /// the status file is used (see [`Config::pause_file_path`]).
    pub pause_file: Option<PathBuf>,
}

impl Default for StatusConfig {
    fn default() -> Self {
        #[cfg(windows)]
        let path = home_dir().join("DuruVPN/status.json");
        #[cfg(unix)]
        let path = {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        // Avoid clashing between users when XDG_RUNTIME_DIR is unavailable.
        let uid = unsafe { libc::geteuid() };
        runtime.join(format!("duru-vpn-{uid}")).join("status.json")
        };
        Self {
            path,
            interval_s: 2,
            pause_file: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogConfig {
    pub level: String,
    /// Log destination hostnames at info level. Off by default (privacy).
    pub log_targets: bool,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".to_owned(),
            log_targets: false,
        }
    }
}

/// How DNS queries are answered when TUN mode is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TunDns {
    /// Answer locally with fake IPs from `virtual_dns_pool`; the fake IP maps
    /// back to the hostname, which is handed to Tor so the exit resolves it.
    #[default]
    Virtual,
    /// Forward queries to `dns_addr` over TCP through the proxy.
    #[serde(alias = "over_tcp", alias = "overtcp")]
    OverTcp,
    /// Forward queries to `dns_addr` over UDP directly (may bypass Tor).
    Direct,
}

impl TunDns {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Virtual => "virtual",
            Self::OverTcp => "over-tcp",
            Self::Direct => "direct",
        }
    }
}

/// How configured Android apps interact with the VPN tunnel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AppBypassMode {
    /// Selected apps bypass the VPN and use the normal connection.
    #[default]
    Exclude,
    /// Only selected apps are routed through the VPN.
    Only,
}

impl AppBypassMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exclude => "exclude",
            Self::Only => "only",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TunConfig {
    /// Create a TUN device and route the system's TCP traffic through Tor.
    pub enabled: bool,
    /// Interface name (1-15 characters).
    pub name: String,
    /// Interface MTU.
    pub mtu: u16,
    /// DNS handling strategy.
    pub dns: TunDns,
    /// Resolver used by the "over-tcp" and "direct" strategies.
    pub dns_addr: IpAddr,
    /// IPv4 prefix for fake-IP answers in "virtual" mode.
    pub virtual_dns_pool: String,
    /// Disable all user split routes without forgetting the list.
    pub bypass_enabled: bool,
    /// Names in the shipped Android service catalog.
    pub bypass_services: Vec<String>,
    /// Guard the tunnel against unintended direct network access.
    pub ip_leak_protection: bool,
    /// Extra destinations (IP or CIDR) that bypass the tunnel.
    pub bypass: Vec<String>,
    /// Android package IDs selected for per-app split tunneling.
    pub bypass_apps: Vec<String>,
    /// Desktop process names (e.g. `firefox.exe`) selected for per-process
    /// split tunneling in the Windows system tunnel. Combined with
    /// `bypass_mode`: `exclude` routes them directly, `only` routes only
    /// them through the VPN. Names only, never paths.
    pub bypass_processes: Vec<String>,
    /// Exclude selected apps from the VPN, or route only selected apps through it.
    pub bypass_mode: AppBypassMode,
    /// Route private networks directly and allow DHCP (routers, printers, NAS).
    pub bypass_lan: bool,
    /// Fail-closed nftables kill switch.
    pub kill_switch: bool,
    /// Maximum concurrent proxied sessions.
    pub max_sessions: usize,
    /// Idle timeout of proxied TCP sessions, in seconds.
    pub tcp_timeout_s: u64,
}

impl Default for TunConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            name: "duru0".to_owned(),
            mtu: 1500,
            dns: TunDns::Virtual,
            dns_addr: IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            virtual_dns_pool: "198.18.0.0/15".to_owned(),
            bypass_enabled: true,
            bypass_services: Vec::new(),
            ip_leak_protection: true,
            bypass: Vec::new(),
            bypass_apps: Vec::new(),
            bypass_processes: Vec::new(),
            bypass_mode: AppBypassMode::Exclude,
            bypass_lan: true,
            kill_switch: true,
            max_sessions: 200,
            tcp_timeout_s: 600,
        }
    }
}

impl TunConfig {
    /// A disabled allowlist must become full-tunnel, never an empty allowlist.
    pub fn android_routing(&self) -> (AppBypassMode, &[String]) {
        if self.bypass_enabled {
            (self.bypass_mode, &self.bypass_apps)
        } else {
            (AppBypassMode::Exclude, &[])
        }
    }

    /// User-configured bypass ranges, parsed.
    pub fn parsed_bypass(&self) -> Result<Vec<IpCidr>> {
        self.bypass
            .iter()
            .map(|raw| {
                raw.parse::<IpCidr>()
                    .with_context(|| format!("tun.bypass entry {raw:?} is not an IP or CIDR"))
            })
            .collect()
    }

    pub fn parsed_pool(&self) -> Result<IpCidr> {
        self.virtual_dns_pool
            .parse::<IpCidr>()
            .with_context(|| {
                format!(
                    "tun.virtual_dns_pool {:?} is not an IPv4 prefix",
                    self.virtual_dns_pool
                )
            })
    }
}

/// How the engine picks bridges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BridgeMode {
    /// Probe candidates, score them (bootstrap time, latency, stability)
    /// and let the engine use the best ones.
    #[default]
    Auto,
    /// Use exactly the bridge the user selected in the app.
    Manual,
}

impl BridgeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BridgesConfig {
    /// Use bridges at all. When off, Tor connects directly.
    pub enabled: bool,
    /// `auto` (probe + rank) or `manual` (user's pick).
    pub mode: BridgeMode,
    /// The exact bridge line chosen by the user in manual mode.
    pub selected: Option<String>,
    /// Include the built-in Tor Browser bridges (obfs4/snowflake/meek).
    pub include_builtin: bool,
    /// Per-transport pluggable-transport binary overrides. Keys are
    /// transport names ("obfs4", "snowflake", ...).
    pub pt_paths: BTreeMap<String, PathBuf>,
    /// Probe timeout per candidate in seconds (bootstrap budget).
    pub probe_timeout_s: u64,
    /// Fetch fresh bridge lines from Tor Project Moat / BridgeDB (and
    /// optionally Onionoo relays) in the background and add them to auto.
    pub auto_update: bool,
    /// Keep monitoring bridge health and scores in the background while the
    /// engine runs.
    pub monitor: bool,
    /// Add fresh plain Tor relays from Onionoo as fallback bridge candidates.
    pub fetch_relays: bool,
    /// How often the fresh bridge feed is refreshed, in seconds.
    pub update_interval_s: u64,
    /// How often selected/stale bridges are re-probed by the monitor, in seconds.
    pub monitor_interval_s: u64,
    /// Maximum number of fetched fresh bridge lines kept in the list.
    pub max_fresh: usize,
    /// Number of best-scoring bridges auto mode hands to Tor.
    pub top_n: usize,
    /// Maximum unprobed candidates probed synchronously at startup.
    pub startup_probe_limit: usize,
    /// Two-letter country override for Moat requests. Moat infers it when omitted.
    pub fetch_country: Option<String>,
}

impl Default for BridgesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: BridgeMode::Auto,
            selected: None,
            include_builtin: true,
            pt_paths: BTreeMap::new(),
            probe_timeout_s: 90,
            auto_update: true,
            monitor: true,
            fetch_relays: true,
            update_interval_s: 24 * 60 * 60,
            monitor_interval_s: 20 * 60,
            max_fresh: 24,
            top_n: 3,
            startup_probe_limit: 0,
            fetch_country: None,
        }
    }
}

impl Config {
    fn validate_share(&self) -> Result<()> {
        let share = &self.share;
        if !(1024..=65535).contains(&share.port) {
            bail!("share.port must be between 1024 and 65535");
        }
        if share.port == self.socks.listen.port() {
            bail!("share.port must differ from socks.listen port {}", self.socks.listen.port());
        }
        let username = share.username.as_str();
        if username.is_empty()
            || username.len() > 64
            || !username.bytes().all(|b| b.is_ascii_graphic() && b != b':')
        {
            bail!("share.username must be 1-64 printable ASCII characters without ':'");
        }
        let password = share.password.as_str();
        if password.len() > 128
            || !password.bytes().all(|b| b.is_ascii_graphic())
            || (share.enabled && password.len() < 12)
        {
            bail!("share.password must be a pairing code of 12-128 printable ASCII characters");
        }
        if share.enabled && !self.socks.listen.ip().is_loopback() {
            bail!("Pair & Share requires socks.listen on a loopback address");
        }
        Ok(())
    }

    fn validate_tun(&mut self) -> Result<()> {
        let tun = &mut self.tun;
        tun.mtu = tun.mtu.clamp(1280, 9000);
        tun.max_sessions = tun.max_sessions.clamp(8, 4096);
        tun.tcp_timeout_s = tun.tcp_timeout_s.clamp(30, 86_400);

        let name = tun.name.as_str();
        if name.is_empty()
            || name.len() > 15
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            bail!("tun.name must be 1-15 characters of ASCII letters, digits, '-', '_' or '.'");
        }

        if !tun.bypass_services.is_empty() {
            let catalog: BTreeMap<String, Vec<String>> =
                serde_json::from_str(include_str!("engine/services.json"))?;
            tun.bypass_services.sort();
            tun.bypass_services.dedup();
            if tun.bypass_services.iter().any(|name| !catalog.contains_key(name)) {
                bail!("Unknown service in tun.bypass_services");
            }
        }
        let mut apps: Vec<String> = Vec::new();
        for raw in std::mem::take(&mut tun.bypass_apps) {
            let name = raw.trim();
            if name.is_empty() {
                continue;
            }
            if !valid_android_package(name) {
                bail!(
                    "tun.bypass_apps entry {name:?} is not an Android package ID such as com.example.app"
                );
            }
            if !apps.iter().any(|existing| existing == name) {
                apps.push(name.to_owned());
            }
        }
        if apps.len() > 512 {
            bail!("tun.bypass_apps may list at most 512 Android packages");
        }
        tun.bypass_apps = apps;
        let mut processes: Vec<String> = Vec::new();
        for raw in std::mem::take(&mut tun.bypass_processes) {
            let name = raw.trim();
            if name.is_empty() {
                continue;
            }
            if !valid_process_name(name) {
                bail!(
                    "tun.bypass_processes entry {name:?} is not a process name such as firefox.exe (names only, no paths)"
                );
            }
            // Windows process names are case-insensitive; keep the first
            // spelling the user wrote.
            if !processes
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(name))
            {
                processes.push(name.to_owned());
            }
        }
        if processes.len() > 512 {
            bail!("tun.bypass_processes may list at most 512 process names");
        }
        tun.bypass_processes = processes;
        let user_bypass = tun.parsed_bypass()?;
        // A default-route bypass would send the whole internet direct
        // while the app shows "connected" — never accept it silently.
        if user_bypass.iter().any(|range| range.network_length() == 0) {
            bail!("tun.bypass must not contain a default route (0.0.0.0/0 or ::/0); that would bypass the tunnel entirely");
        }
        let pool = tun.parsed_pool()?;
        if !matches!(pool, IpCidr::V4(_)) {
            bail!("tun.virtual_dns_pool must be an IPv4 prefix, e.g. 198.18.0.0/15");
        }
        if tun.dns == TunDns::Virtual && pool.network_length() > 28 {
            bail!("tun.virtual_dns_pool is too small; use a prefix of at least /28");
        }
        if tun.dns != TunDns::Virtual && tun.dns_addr.is_unspecified() {
            bail!("tun.dns_addr must be set when tun.dns is not \"virtual\"");
        }

        if tun.dns == TunDns::OverTcp
            && (tun.dns_addr.is_loopback() || tun.dns_addr.is_multicast()
                || matches!(tun.dns_addr, IpAddr::V4(ip) if ip.is_broadcast() || ip.octets()[0] == 0))
        {
            bail!("Choose a unicast DNS server outside the local device");
        }

        // A bypass range wins over the tunnel route, so it must not swallow
        // the fake-IP pool.
        if tun.bypass_enabled && tun.dns == TunDns::Virtual {
            let mut ranges: Vec<IpCidr> = user_bypass;
            if tun.bypass_lan {
                ranges.extend(
                    LAN_BYPASS_V4
                        .iter()
                        .map(|raw| raw.parse::<IpCidr>().expect("built-in CIDR")),
                );
            }
            for range in ranges {
                if overlaps(&pool, &range) {
                    bail!(
                        "tun.virtual_dns_pool {} overlaps with bypass range {range}; pick a different pool or bypass range",
                        tun.virtual_dns_pool
                    );
                }
            }
        }
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read configuration {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse configuration {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&mut self) -> Result<()> {
        // Windows system tunnel is supported via the bundled sing-box
        // front-end (see `engine::tun`); it needs an elevated process,
        // which is checked when the tunnel actually starts.
        self.validate_settings()?;
        std::fs::create_dir_all(&self.paths.data_dir)
            .with_context(|| format!("failed to create {}", self.paths.data_dir.display()))?;
        std::fs::create_dir_all(&self.paths.cache_dir)
            .with_context(|| format!("failed to create {}", self.paths.cache_dir.display()))?;
        if let Some(parent) = self.status.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        Ok(())
    }

    /// Check edits before writing them, without creating runtime directories.
    pub fn validate_settings(&mut self) -> Result<()> {
        self.tor.lanes = self.tor.lanes.clamp(1, 16);
        self.tor.connect_timeout_s = self.tor.connect_timeout_s.clamp(3, 300);
        self.tor.connect_attempts = self.tor.connect_attempts.clamp(1, 8);
        self.tor.request_timeout_s = self.tor.request_timeout_s.clamp(5, 600);
        self.tor.request_max_retries = self.tor.request_max_retries.clamp(1, 64);
        self.tor.exit_country = clean_opt(self.tor.exit_country.take())
            .map(|code| code.trim().to_ascii_uppercase());
        if let Some(code) = &self.tor.exit_country {
            if code.len() != 2 || !code.bytes().all(|c| c.is_ascii_uppercase()) {
                bail!("tor.exit_country must be a two-letter country code such as NL");
            }
        }

        let (host, port) = split_target(&self.tor.prewarm_target)
            .context("tor.prewarm_target must be in host:port form")?;
        if host.is_empty() || port == 0 {
            bail!("tor.prewarm_target must be in host:port form");
        }

        if !self.socks.listen.ip().is_loopback() && !self.socks.allow_non_loopback {
            bail!(
                "socks.listen is {}, but only loopback is allowed unless socks.allow_non_loopback = true",
                self.socks.listen
            );
        }
        if self.socks.password.as_deref() == Some("") {
            bail!("socks.password must not be empty; remove it or set a real password");
        }
        if (self.socks.password.is_some() || self.socks.password_file.is_some())
            && self.socks.username.is_empty()
        {
            bail!("socks.username must not be empty when a password is configured");
        }
        self.validate_share()?;
        if self.engine.backend == BackendKind::Aether {
            // Aether's local SOCKS5 listener has no authentication. Never let it
            // be reachable from the network.
            if !self.socks.listen.ip().is_loopback() || self.socks.allow_non_loopback {
                bail!(
                    "the Aether engine's SOCKS proxy has no authentication; keep socks.listen on loopback and socks.allow_non_loopback = false"
                );
            }
        }
        if self.engine.backend == BackendKind::Chain {
            use BackendKind::*;
            let hops = &self.engine.chain;
            if !(2..=3).contains(&hops.len()) || hops.iter().enumerate().any(|(i, h)| {
                matches!(h, Chain | Auto | DnsTunnel) || hops[..i].contains(h)
            }) {
                bail!("Choose two or three distinct engines in entry-to-exit order");
            }
            if hops.windows(2).any(|p| p[1] == Proton && p[0] != Aether) {
                bail!("Proton needs UDP. Place it first or directly after Aether; a Lantern hop in front of it cannot carry WireGuard");
            }
            if self.tun.enabled && !chain_tun_supported(hops, cfg!(windows)) {
                bail!("Linux system tunneling supports Aether → Proton. Other chains require local proxy mode");
            }
            if hops[1..].contains(&Tor) && self.bridges.enabled {
                bail!("Place Tor first to use bridges or turn off bridges");
            }
            if hops.contains(&Aether) && self.engine.aether_mode != AetherMode::Aether {
                bail!("Select standalone Aether for a custom chain");
            }
            if hops[1..].contains(&Aether) && self.engine.aether_protocol != AetherProtocol::Masque {
                bail!("Aether after another engine requires MASQUE");
            }
        }
        if matches!(self.engine.backend, BackendKind::Lantern | BackendKind::Subscription | BackendKind::Psiphon | BackendKind::Xray | BackendKind::SingBox | BackendKind::Proton | BackendKind::DnsTunnel | BackendKind::Chain) {
            if self.socks.listen.ip() != std::net::Ipv4Addr::LOCALHOST
                || self.socks.listen.port() == 0
                || self.socks.allow_non_loopback
            {
                bail!("This mode requires socks.listen on 127.0.0.1 with a fixed, nonzero port");
            }
            if self.socks.password.is_some() || self.socks.password_file.is_some() {
                bail!("This SOCKS listener does not support local password authentication");
            }
        }
        if self.engine.backend == BackendKind::DnsTunnel {
            self.validate_dns_tunnel()?;
        }
        let region = self.engine.psiphon_region.trim().to_ascii_uppercase();
        if !region.is_empty() && (region.len() != 2 || !region.bytes().all(|c| c.is_ascii_uppercase())) {
            bail!("Psiphon region must be a two-letter country code");
        }
        self.engine.psiphon_region = region;
        if !matches!(self.engine.psiphon_protocol.as_str(), "auto" | "normal" | "conduit" | "cdn" | "cdn-https" | "cdn-http" | "cdn-quic") {
            bail!("Invalid Psiphon protocol");
        }
        self.engine.aether_peer = clean_opt(self.engine.aether_peer.take());
        if let Some(peer) = &self.engine.aether_peer {
            if peer.parse::<SocketAddr>().is_err() {
                bail!("engine.aether_peer must be an ip:port gateway address");
            }
        }
        self.engine.aether_exit_loc = clean_opt(self.engine.aether_exit_loc.take());
        if let Some(loc) = &self.engine.aether_exit_loc {
            if loc.len() > 120
                || !loc
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '!' | '-' | '_'))
            {
                bail!("engine.aether_exit_loc must look like `!IR,RU` or `DE,SE`");
            }
        }
        self.engine.aether_binary = self
            .engine
            .aether_binary
            .take()
            .filter(|path| !path.as_os_str().is_empty());
        self.engine.lantern_country = clean_opt(self.engine.lantern_country.take())
            .map(|code| code.trim().to_ascii_uppercase());
        if let Some(code) = &self.engine.lantern_country {
            if code.len() != 2 || !code.bytes().all(|c| c.is_ascii_uppercase()) {
                bail!("engine.lantern_country must be a two-letter country code such as DE");
            }
        }
        if self.status.interval_s == 0 {
            bail!("status.interval_s must be at least 1");
        }

        self.validate_tun()?;

        self.bridges.probe_timeout_s = self.bridges.probe_timeout_s.clamp(15, 300);
        self.bridges.update_interval_s = self.bridges.update_interval_s.clamp(300, 7 * 86_400);
        self.bridges.monitor_interval_s = self.bridges.monitor_interval_s.clamp(60, 86_400);
        self.bridges.max_fresh = self.bridges.max_fresh.clamp(4, 64);
        self.bridges.top_n = self.bridges.top_n.clamp(1, 6);
        self.bridges.startup_probe_limit = self.bridges.startup_probe_limit.clamp(0, 12);
        self.bridges.fetch_country = clean_opt(self.bridges.fetch_country.take())
            .map(|code| code.to_ascii_uppercase());
        if let Some(code) = &self.bridges.fetch_country {
            if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
                bail!("bridges.fetch_country must be a two-letter country code such as `IR` or `DE`");
            }
        }
        let selected = self.bridges.selected.take().map(|line| line.trim().to_owned());
        self.bridges.selected = selected.filter(|line| !line.is_empty());

        self.engine.dns_binary = self.engine.dns_binary.take().filter(|path| !path.as_os_str().is_empty());

        Ok(())
    }

    fn validate_dns_tunnel(&mut self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if self.tun.enabled {
            bail!("DNS Tunnel needs Local proxy mode on Linux: its DNS sockets cannot bypass the System Tunnel");
        }
        let provider = self.engine.dns_provider;
        let domain = self.engine.dns_domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if domain.is_empty() {
            bail!("Set the DNS tunnel domain (the delegated tunnel zone, e.g. t.example.com)");
        }
        if domain.len() > 253
            || !domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            bail!("engine.dns_domain must be a valid DNS name such as t.example.com");
        }
        self.engine.dns_domain = domain;
        self.engine.dns_pubkey = self.engine.dns_pubkey.trim().to_owned();
        match provider {
            DnsProvider::MasterDns | DnsProvider::StormDns => {
                let (name, id) = dns_encryption_method(&self.engine.dns_encryption)?;
                self.engine.dns_encryption = name.to_owned();
                if id != 0 && self.engine.dns_key.trim().is_empty() {
                    bail!("Set the DNS tunnel encryption key (it must match the server key)");
                }
                if self.engine.dns_key.len() > 4096 {
                    bail!("engine.dns_key is too long");
                }
                let lines = dns_resolver_lines(&self.engine.dns_resolvers);
                if lines.is_empty() {
                    bail!("Add at least one DNS resolver for the DNS tunnel");
                }
                for line in &lines {
                    if !valid_dns_resolver_addr(line, true) {
                        bail!("Invalid DNS resolver `{line}`; use an IP, IP:port or CIDR range");
                    }
                }
            }
            DnsProvider::Dnstt => {
                if self.engine.dns_pubkey.len() != 64
                    || !self.engine.dns_pubkey.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    bail!("DNSTT needs the 64-character hex server public key (server.pub)");
                }
                self.engine.dns_pubkey = self.engine.dns_pubkey.to_ascii_lowercase();
                let lines = dns_resolver_lines(&self.engine.dns_resolvers);
                if lines.len() != 1 {
                    bail!("DNSTT supports exactly one resolver; use VayDNS or Soar for several resolvers");
                }
                validate_dnstt_resolver(&lines[0], false)?;
            }
            DnsProvider::VayDns => {
                if self.engine.dns_pubkey.len() != 64
                    || !self.engine.dns_pubkey.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    bail!("VayDNS needs the 64-character hex server public key (server.pub)");
                }
                self.engine.dns_pubkey = self.engine.dns_pubkey.to_ascii_lowercase();
                let lines = dns_resolver_lines(&self.engine.dns_resolvers);
                if lines.is_empty() {
                    bail!("Add at least one DNS resolver (udp://, tcp://, dot:// or doh://)");
                }
                for line in &lines {
                    validate_dnstt_resolver(line, true)?;
                }
            }
            DnsProvider::Soar => {
                use base64::{Engine, engine::general_purpose::STANDARD};
                let valid = STANDARD
                    .decode(self.engine.dns_pubkey.as_bytes())
                    .is_ok_and(|bytes| bytes.len() == 32);
                if !valid {
                    bail!("Soar needs the server's base64 32-byte Ed25519 public key");
                }
                let lines = dns_resolver_lines(&self.engine.dns_resolvers);
                for line in &lines {
                    if !valid_dns_resolver_addr(line, false) {
                        bail!("Invalid Soar resolver `{line}`; use an IP or IP:port");
                    }
                }
                if lines.is_empty() && !self.engine.dns_discovery {
                    bail!("Add a Soar resolver or enable resolver discovery");
                }
                let transport = self.engine.dns_transport.trim().to_ascii_lowercase();
                self.engine.dns_transport = match transport.as_str() {
                    "" | "auto" => "auto".to_owned(),
                    "on" | "only" | "off" => transport,
                    _ => bail!("engine.dns_transport must be auto, on, only or off"),
                };
            }
        }
        if provider != DnsProvider::Soar {
            self.engine.dns_country = None;
            self.engine.dns_transport = "auto".to_owned();
        }
        if let Some(country) = clean_opt(self.engine.dns_country.take()) {
            let upper = country.to_ascii_uppercase();
            if upper.len() != 2 || !upper.bytes().all(|b| b.is_ascii_alphabetic()) {
                bail!("engine.dns_country must be a two-letter country code such as IR");
            }
            self.engine.dns_country = Some(upper);
        }
        Ok(())
    }
}

/// Map the MasterDNS/StormDNS encryption name to the config id used by the
/// clients (0 = none, 1 = XOR, 2 = ChaCha20, 3/4/5 = AES-GCM).
pub(crate) fn dns_encryption_method(raw: &str) -> Result<(&'static str, u8)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "chacha20" => Ok(("chacha20", 2)),
        "none" => Ok(("none", 0)),
        "xor" => Ok(("xor", 1)),
        "aes-128-gcm" => Ok(("aes-128-gcm", 3)),
        "aes-192-gcm" => Ok(("aes-192-gcm", 4)),
        "aes-256-gcm" => Ok(("aes-256-gcm", 5)),
        other => bail!(
            "engine.dns_encryption `{other}` must be none, xor, chacha20, aes-128-gcm, aes-192-gcm or aes-256-gcm"
        ),
    }
}

/// Split the resolver text field into clean entries (newline or comma separated).
pub(crate) fn dns_resolver_lines(raw: &str) -> Vec<String> {
    raw.split(['\n', '\r', ','])
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn valid_dns_resolver_addr(line: &str, allow_prefix: bool) -> bool {
    let text = line.trim();
    if text.is_empty() || text.len() > 300 || text.chars().any(char::is_whitespace) {
        return false;
    }
    if text.parse::<IpAddr>().is_ok() || text.parse::<SocketAddr>().is_ok() {
        return true;
    }
    if !allow_prefix {
        return false;
    }
    let Some((addr, rest)) = text.split_once('/') else {
        return false;
    };
    if addr.parse::<IpAddr>().is_err() {
        return false;
    }
    let (bits, port_ok) = match rest.split_once(':') {
        Some((bits, port)) => (bits, port.parse::<u16>().is_ok_and(|p| p != 0)),
        None => (rest, true),
    };
    if !port_ok {
        return false;
    }
    let Ok(bits) = bits.parse::<u8>() else {
        return false;
    };
    let max = if addr.parse::<std::net::Ipv4Addr>().is_ok() { 32 } else { 128 };
    bits <= max
}

fn validate_dnstt_resolver(line: &str, allow_tcp: bool) -> Result<()> {
    let text = line.trim();
    if text.is_empty() || text.len() > 400 || text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("Invalid DNS resolver `{line}`");
    }
    if let Some(url) = text.strip_prefix("doh://") {
        if !url.starts_with("https://") {
            bail!("DoH resolver `{text}` must contain an https:// URL (doh://https://...)");
        }
        return Ok(());
    }
    if text.starts_with("https://") {
        return Ok(());
    }
    for scheme in ["udp://", "dot://", "tcp://"] {
        if let Some(addr) = text.strip_prefix(scheme) {
            if addr.is_empty() {
                bail!("DNS resolver `{text}` is missing an address");
            }
            if scheme == "tcp://" && !allow_tcp {
                bail!("DNSTT does not support TCP DNS; use udp://, dot:// or doh:// (or choose VayDNS)");
            }
            return Ok(());
        }
    }
    if text.contains("://") {
        bail!("Unsupported DNS resolver scheme in `{text}`");
    }
    Ok(())
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value
        .map(|raw| raw.trim().to_owned())
        .filter(|raw| !raw.is_empty())
}

/// Whether a chain may run behind the system tunnel. On Linux only
/// Aether → Proton works: the entry hop's sockets carry the bypass mark
/// and Proton's WireGuard-over-UDP needs Aether in front of it. On
/// Windows the sing-box front-end routes by process name, so every
/// engine process bypasses the tunnel by name and any chain works.
/// Pure so both platforms' rules are unit-testable anywhere.
pub fn chain_tun_supported(hops: &[BackendKind], windows: bool) -> bool {
    windows || hops == [BackendKind::Aether, BackendKind::Proton]
}

/// A desktop process name for per-process split tunneling: a bare file
/// name such as `firefox.exe`, never a path. Spaces and parentheses are
/// allowed (real Windows process names have them); path separators,
/// drive/wildcard characters and control characters are not.
pub fn valid_process_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

/// Android application IDs have at least two dot-separated segments, each
/// starting with an ASCII letter and continuing with letters, digits or `_`.
pub fn valid_android_package(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    let mut segments = 0;
    for segment in name.split('.') {
        let mut bytes = segment.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !first.is_ascii_alphabetic() {
            return false;
        }
        if !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
            return false;
        }
        segments += 1;
    }
    segments >= 2
}

pub fn split_target(target: &str) -> Option<(String, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let port = port.parse().ok()?;
    Some((host.to_owned(), port))
}

fn overlaps(a: &IpCidr, b: &IpCidr) -> bool {
    let (a_first, a_last) = (a.first_address(), a.last_address());
    let (b_first, b_last) = (b.first_address(), b.last_address());
    a.contains(&b_first)
        || a.contains(&b_last)
        || b.contains(&a_first)
        || b.contains(&a_last)
}

fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_config_uses_defaults() {
        let mut cfg: Config = toml::from_str("").expect("empty config should parse");
        cfg.validate().expect("defaults should validate");
        assert_eq!(cfg.tor.lanes, 4);
        assert_eq!(cfg.tor.connect_mode, ConnectMode::Optimistic);
        assert_eq!(cfg.socks.listen, "127.0.0.1:19050".parse().unwrap());
        assert_eq!(cfg.bridges.startup_probe_limit, 0);
    }

    #[test]
    fn lanes_are_clamped() {
        let mut cfg: Config = toml::from_str("[tor]\nlanes = 99\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.tor.lanes, 16);
    }

    #[test]
    fn default_route_bypass_and_empty_password_are_rejected() {
        let mut cfg: Config =
            toml::from_str("[tun]\nbypass = [\"0.0.0.0/0\"]\n").unwrap();
        assert!(cfg.validate().is_err());
        let mut cfg: Config =
            toml::from_str("[tun]\nbypass = [\"::/0\"]\n").unwrap();
        assert!(cfg.validate().is_err());
        let mut cfg: Config =
            toml::from_str("[socks]\nusername = \"u\"\npassword = \"\"\n").unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn public_socks_requires_opt_in() {
        let mut cfg: Config = toml::from_str("[socks]\nlisten = \"0.0.0.0:9999\"\n").unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn split_target_works() {
        assert_eq!(
            split_target("example.com:443"),
            Some(("example.com".to_owned(), 443))
        );
        assert_eq!(split_target("nope"), None);
    }

    #[test]
    fn aether_engine_config_parses_and_validates() {
        let raw = r#"
[engine]
backend = "aether"
aether_mode = "tor-aether"
aether_protocol = "wg"
aether_scan = "thorough"
aether_ip = "dual"
aether_noize = "gfw"
aether_h2 = true
aether_fragment = true
aether_quick_reconnect = false
aether_peer = " 162.159.192.1:2408 "
aether_exit_loc = " !IR,RU "
"#;
        let mut cfg: Config = toml::from_str(raw).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.engine.backend, BackendKind::Aether);
        assert_eq!(cfg.engine.aether_mode, AetherMode::TorAether);
        assert_eq!(cfg.engine.aether_protocol, AetherProtocol::Wg);
        assert_eq!(cfg.engine.aether_scan, AetherScan::Thorough);
        assert_eq!(cfg.engine.aether_ip, AetherIp::Dual);
        assert_eq!(cfg.engine.aether_noize, AetherNoize::Gfw);
        assert!(cfg.engine.aether_h2);
        assert!(cfg.engine.aether_fragment);
        assert!(!cfg.engine.aether_quick_reconnect);
        assert_eq!(cfg.engine.aether_peer.as_deref(), Some("162.159.192.1:2408"));
        assert_eq!(cfg.engine.aether_exit_loc.as_deref(), Some("!IR,RU"));
    }

    #[test]
    fn aether_engine_requires_loopback_socks() {
        let raw = r#"
[engine]
backend = "aether"

[socks]
listen = "127.0.0.1:19050"
allow_non_loopback = true
"#;
        let mut cfg: Config = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn aether_peer_must_be_ip_port() {
        let raw = r#"
[engine]
backend = "aether"
aether_peer = "--help"
"#;
        let mut cfg: Config = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn redacted_config_hides_the_socks_password() {
        let mut cfg = Config::default();
        cfg.socks.username = "alice".to_owned();
        cfg.socks.password = Some("super-secret".to_owned());
        cfg.share.password = "PAIR-CODE-SECRET".to_owned();
        let safe = cfg.redacted();
        assert_eq!(safe.socks.password.as_deref(), Some("<redacted>"));
        assert_eq!(safe.socks.username, "alice");
        assert_eq!(cfg.socks.password.as_deref(), Some("super-secret"));
        assert_eq!(safe.share.password, "<redacted>");
        assert_eq!(cfg.share.password, "PAIR-CODE-SECRET");
    }

    #[test]
    fn pair_and_share_requires_a_strong_code_and_loopback_upstream() {
        let mut cfg: Config = toml::from_str(
            r#"
[share]
enabled = true
port = 19051
username = "duru"
password = "ABCD-EFGH-JKLM-NPQR"
"#,
        )
        .unwrap();
        cfg.validate().unwrap();
        assert!(cfg.share.enabled);
        assert_eq!(cfg.share.port, 19051);

        // A disabled share may keep its generated code, but a short code is
        // never accepted when enabled.
        let mut short: Config = toml::from_str(
            "[share]\nenabled = true\npassword = \"short\"\n",
        )
        .unwrap();
        assert!(short.validate().is_err());

        let mut colliding: Config = toml::from_str(
            "[share]\nenabled = true\nport = 19050\npassword = \"ABCD-EFGH-JKLM-NPQR\"\n",
        )
        .unwrap();
        assert!(colliding.validate().is_err());

        let mut public: Config = toml::from_str(
            r#"
[socks]
listen = "0.0.0.0:19050"
allow_non_loopback = true

[share]
enabled = true
port = 19051
password = "ABCD-EFGH-JKLM-NPQR"
"#,
        )
        .unwrap();
        assert!(public.validate().is_err());
        public.share.enabled = false;
        public.validate().unwrap();
    }

    #[test]
    fn privacy_defaults_and_disabled_allowlist_are_safe() {
        let mut cfg = Config::default();
        assert!(cfg.tun.bypass_enabled && cfg.tun.ip_leak_protection);
        cfg.tun.bypass_mode = AppBypassMode::Only;
        cfg.tun.bypass_apps.push("com.example.app".into());
        cfg.tun.bypass_enabled = false;
        assert_eq!(cfg.tun.android_routing(), (AppBypassMode::Exclude, &[][..]));
        cfg.tun.bypass_enabled = true;
        assert_eq!(cfg.tun.android_routing(), (AppBypassMode::Only, cfg.tun.bypass_apps.as_slice()));
        cfg.tun.dns = TunDns::OverTcp;
        for addr in ["127.0.0.1", "0.0.0.0", "224.1.1.1", "::1"] {
            cfg.tun.dns_addr = addr.parse().unwrap();
            assert!(cfg.validate_tun().is_err());
        }
        cfg.tun.dns_addr = "9.9.9.9".parse().unwrap();
        cfg.validate_tun().unwrap();
    }

    #[test]
    fn android_bypass_apps_are_normalized_and_validated() {
        let mut cfg: Config = toml::from_str(
            r#"
[tun]
bypass_mode = "only"
bypass_apps = [" com.example.app ", "", "com.example.app", "org.mozilla.firefox"]
"#,
        )
        .unwrap();
        cfg.validate().unwrap();
        assert_eq!(
            cfg.tun.bypass_apps,
            vec!["com.example.app".to_owned(), "org.mozilla.firefox".to_owned()]
        );
        assert_eq!(cfg.tun.bypass_mode, AppBypassMode::Only);

        for bad in ["single", "com..example", ".com.example", "1com.example", "com.1app", "com.ex-ample", "com.example!"] {
            let raw = format!("[tun]\nbypass_apps = [\"{bad}\"]\n");
            let mut cfg: Config = toml::from_str(&raw).unwrap();
            assert!(cfg.validate().is_err(), "{bad:?} should be rejected");
        }

        let mut cfg: Config = toml::from_str("[tun]\nbypass_mode = \"exclude\"\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.tun.bypass_mode, AppBypassMode::Exclude);
    }

    #[test]
    fn exit_country_is_validated_and_normalized() {
        let mut cfg: Config = toml::from_str("[tor]\nexit_country = \" nl \"\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.tor.exit_country.as_deref(), Some("NL"));

        let mut cfg: Config = toml::from_str("[tor]\nexit_country = \"nld\"\n").unwrap();
        assert!(cfg.validate().is_err());

        let mut cfg: Config = toml::from_str("[tor]\nexit_country = \"1!\"\n").unwrap();
        assert!(cfg.validate().is_err());

        let mut cfg: Config = toml::from_str("[tor]\nexit_country = \"\"\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.tor.exit_country, None);
    }

    #[test]
    fn lantern_country_is_validated_and_normalized() {
        let mut cfg: Config =
            toml::from_str("[engine]\nbackend = \"lantern\"\nlantern_country = \" de \"\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.engine.lantern_country.as_deref(), Some("DE"));

        let mut cfg: Config =
            toml::from_str("[engine]\nbackend = \"lantern\"\nlantern_country = \"deu\"\n").unwrap();
        assert!(cfg.validate().is_err());

        // Absent or empty means Smart Location.
        let mut cfg: Config =
            toml::from_str("[engine]\nbackend = \"lantern\"\nlantern_country = \"\"\n").unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.engine.lantern_country, None);
    }

    #[test]
    fn bypass_processes_are_normalized_and_validated() {
        let mut cfg: Config = toml::from_str(
            r#"
[tun]
enabled = true
bypass_mode = "only"
bypass_processes = [" firefox.exe ", "", "Firefox.EXE", "Code - Insiders.exe", "steam"]
"#,
        )
        .unwrap();
        cfg.validate().unwrap();
        assert_eq!(
            cfg.tun.bypass_processes,
            vec![
                "firefox.exe".to_owned(),
                "Code - Insiders.exe".to_owned(),
                "steam".to_owned()
            ]
        );

        for bad in [
            "C:\\Program Files\\firefox.exe",
            "bin/firefox.exe",
            "..\\firefox.exe",
            "fire*.exe",
            "firefox.exe|calc",
            ".exe",
            "..",
        ] {
            let raw = format!("[tun]\nbypass_processes = [{bad:?}]\n");
            let mut cfg: Config = toml::from_str(&raw).unwrap();
            assert!(cfg.validate().is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn chain_tun_rules_differ_between_windows_and_linux() {
        use BackendKind::*;
        // Windows process-name routing lets any chain use the tunnel.
        assert!(chain_tun_supported(&[Tor, Aether], true));
        assert!(chain_tun_supported(&[Psiphon, Xray, Tor], true));
        assert!(chain_tun_supported(&[Aether, Proton], true));
        // Linux keeps the Aether → Proton restriction.
        assert!(chain_tun_supported(&[Aether, Proton], false));
        assert!(!chain_tun_supported(&[Tor, Aether], false));
        assert!(!chain_tun_supported(&[Aether, Tor], false));
        // Lantern chains tunnel on Windows (process-name bypass) but not
        // on Linux, where Radiance sockets carry no bypass mark.
        assert!(chain_tun_supported(&[Lantern, Tor], true));
        assert!(chain_tun_supported(&[Tor, Lantern], true));
        assert!(!chain_tun_supported(&[Lantern, Tor], false));
        assert!(!chain_tun_supported(&[Tor, Lantern], false));
    }

    #[test]
    fn lantern_may_be_any_chain_hop_except_before_proton() {
        let mut cfg = Config::default();
        cfg.engine.backend = BackendKind::Chain;
        for hops in [
            vec![BackendKind::Lantern, BackendKind::Tor],
            vec![BackendKind::Tor, BackendKind::Lantern],
            vec![BackendKind::Lantern, BackendKind::Subscription],
            vec![BackendKind::Subscription, BackendKind::Lantern],
            vec![BackendKind::Lantern, BackendKind::Aether, BackendKind::Proton],
            vec![BackendKind::Psiphon, BackendKind::Lantern, BackendKind::Tor],
        ] {
            cfg.engine.chain = hops;
            cfg.validate_settings().unwrap();
        }
        for hops in [
            vec![BackendKind::Lantern, BackendKind::Proton],
            vec![BackendKind::Lantern, BackendKind::Lantern],
            vec![BackendKind::Tor, BackendKind::Lantern, BackendKind::Proton],
        ] {
            cfg.engine.chain = hops;
            assert!(cfg.validate_settings().is_err());
        }
    }

    #[test]
    fn dns_tunnel_providers_validate_their_fields() {
        let mut cfg: Config = toml::from_str(
            r#"
[engine]
backend = "dns-tunnel"
dns_provider = "masterdns"
dns_domain = " T.Example.COM. "
dns_resolvers = "8.8.8.8, 1.1.1.1:5353"
dns_encryption = "chacha20"
dns_key = "secret"
"#,
        )
        .unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.engine.dns_domain, "t.example.com");
        assert_eq!(cfg.engine.dns_encryption, "chacha20");

        // MasterDNS requires a key unless encryption is none.
        cfg.engine.dns_encryption = "none".into();
        cfg.engine.dns_key.clear();
        cfg.validate().unwrap();
        cfg.engine.dns_encryption = "xor".into();
        assert!(cfg.validate().is_err());

        // DNSTT: one resolver, 64 hex key.
        cfg.engine.dns_provider = DnsProvider::Dnstt;
        cfg.engine.dns_pubkey = "a".repeat(64);
        cfg.engine.dns_resolvers = "doh://https://dns.google/dns-query".into();
        cfg.validate().unwrap();
        cfg.engine.dns_resolvers = "udp://8.8.8.8\nudp://1.1.1.1".into();
        assert!(cfg.validate().is_err());
        cfg.engine.dns_resolvers = "tcp://1.1.1.1".into();
        assert!(cfg.validate().is_err());
        cfg.engine.dns_resolvers = "udp://8.8.8.8".into();
        cfg.engine.dns_pubkey = "not-a-key".into();
        assert!(cfg.validate().is_err());

        // VayDNS: several mixed resolvers including TCP.
        cfg.engine.dns_provider = DnsProvider::VayDns;
        cfg.engine.dns_pubkey = "b".repeat(64);
        cfg.engine.dns_resolvers = "udp://8.8.8.8\ntcp://1.1.1.1\ndot://dns.google\ndoh://https://dns.google/dns-query".into();
        cfg.validate().unwrap();

        // Soar: base64 32-byte key, discovery or resolvers required.
        cfg.engine.dns_provider = DnsProvider::Soar;
        cfg.engine.dns_pubkey = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into();
        cfg.engine.dns_resolvers.clear();
        cfg.engine.dns_discovery = false;
        assert!(cfg.validate().is_err());
        cfg.engine.dns_discovery = true;
        cfg.engine.dns_country = Some("ir".into());
        cfg.engine.dns_transport = "only".into();
        cfg.validate().unwrap();
        assert_eq!(cfg.engine.dns_country.as_deref(), Some("IR"));
        assert_eq!(cfg.engine.dns_transport, "only");

        // DNS tunnel is standalone and cannot be a chain hop.
        let mut chained = Config::default();
        chained.engine.backend = BackendKind::Chain;
        chained.engine.chain = vec![BackendKind::DnsTunnel, BackendKind::Tor];
        assert!(chained.validate().is_err());
    }

    #[test]
    fn pause_file_defaults_next_to_status_and_honors_override() {
        let mut cfg = Config::default();
        cfg.status.path = PathBuf::from("/run/duru/status.json");
        assert_eq!(cfg.pause_file_path(), PathBuf::from("/run/duru/pause.flag"));
        cfg.status.pause_file = Some(PathBuf::from("/elsewhere/hold.flag"));
        assert_eq!(cfg.pause_file_path(), PathBuf::from("/elsewhere/hold.flag"));
        cfg.status.pause_file = None;
        cfg.status.path = PathBuf::from("status.json");
        assert_eq!(cfg.pause_file_path(), PathBuf::from("pause.flag"));
    }
}
