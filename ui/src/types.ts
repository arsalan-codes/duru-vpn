export type EngineState =
  | "stopped"
  | "starting"
  | "running"
  | "external"
  | "error";

export type ConnectMode = "optimistic" | "strict";

/** Runtime platform reported by the backend; never a build-time flag. */
export type Platform = "android" | "linux" | "windows";

export type AppBypassMode = "exclude" | "only";

export interface InstalledApp {
  package: string;
  label: string;
  system: boolean;
  icon: string;
}

export interface InstalledAppsResponse {
  apps: InstalledApp[];
  supported?: boolean;
}

export interface ShareAddress {
  interface: string;
  address: string;
  label: string;
  primary: boolean;
}

export interface ShareStatus {
  active: boolean;
  port?: number | null;
  clients: number;
  error: string | null;
  addresses: ShareAddress[];
}

export type Page = "dashboard" | "settings" | "logs";

export interface TunSnapshot {
  enabled: boolean;
  active: boolean;
  name: string;
  kill_switch: boolean;
  dns: string;
  /** Exact TUN failure from the engine; absent on older engines. */
  error?: string | null;
}

export interface BridgesSnapshot {
  enabled: boolean;
  mode: string;
  active: boolean;
  count: number;
  transports: string[];
  summary: string;
  fresh?: number;
  feed_at?: number;
  feed_source?: string;
  feed_country?: string | null;
  feed_error?: string | null;
  monitor_at?: number;
  monitor_interval_s?: number;
}

export interface BridgeEntry {
  provider?: string | null;
  successes?: number;
  attempts?: number;
  line: string;
  transport: string;
  address: string;
  source: "builtin" | "user" | "fresh";
  available: boolean;
  score: number | null;
  last_ok: boolean | null;
  bootstrap_ms: number | null;
  latency_ms: number | null;
  error: string | null;
  probed_at: number | null;
  chosen: boolean;
}

export interface BridgeReport {
  enabled: boolean;
  mode: "auto" | "manual";
  selected: string | null;
  include_builtin: boolean;
  fresh: number;
  feed_at: number;
  feed_source: string;
  feed_country: string | null;
  feed_error: string | null;
  monitor_at: number;
  monitor_rounds: number;
  auto_update: boolean;
  monitor: boolean;
  fetch_relays: boolean;
  update_interval_s: number;
  monitor_interval_s: number;
  max_fresh: number;
  top_n: number;
  startup_probe_limit: number;
  entries: BridgeEntry[];
}

export interface Snapshot {
  version: string;
  pid: number;
  running: boolean;
  state: string;
  started_at: number;
  updated_at: number;
  bootstrap_fraction: number;
  bootstrap_ready: boolean;
  blocked: boolean;
  blocked_reason?: string | null;
  /** Manual pause reported by the engine; absent on older engines. */
  paused?: boolean | null;
  mode: ConnectMode;
  backend?: string;
  auto_route?: string | null;
  aether_mode?: string | null;
  lanes: number;
  socks: string;
  tun?: TunSnapshot | null;
  bridges?: BridgesSnapshot | null;
  /** Startup phase; absent on older engines (generic "Connecting"). */
  phase?:
    | "starting"
    | "installing_tun"
    | "bootstrapping"
    | "socks_ready"
    | "installing_routes"
    | "verifying"
    | "connected"
    | "waiting_network"
    | "retrying"
    | string
    | null;
  /** Exact System Tunnel failure string; absent/null when TUN is fine. */
  tun_error?: string | null;
  /** Free-form connect-stage detail (e.g. candidate being tried). */
  connect_phase?: string | null;
  connect_detail?: string | null;
  candidate?: string | null;
  /** Per-stage durations: `{stage: ms}` or `[{stage, ms}]`. */
  stage_timings?:
    | Record<string, number>
    | Array<{ stage?: string; name?: string; ms?: number; duration_ms?: number }>
    | null;
  phase_timings?: Snapshot["stage_timings"];
  /** Honest route quality from the engine's exit watchdog. */
  route_health?: RouteHealth | null;
}

export interface RouteHealth {
  state: "healthy" | "degraded" | "switching" | "down" | string;
  reason?: string | null;
  latency_ms?: number | null;
  baseline_ms?: number | null;
  failures: number;
  switches: number;
  since: number;
}

export interface Settings {
  lanes: number;
  connect_mode: ConnectMode;
  connect_timeout_s: number;
  connect_attempts: number;
  prewarm: boolean;
  exit_country: string | null;
  socks_listen: string;
  share_enabled: boolean;
  share_port: number;
  share_username: string;
  share_password: string;
  log_targets: boolean;
  tun_enabled: boolean;
  tun_kill_switch: boolean;
  tun_dns: "virtual" | "direct" | "over-tcp";
  tun_dns_addr: string;
  bypass_enabled: boolean;
  ip_leak_protection: boolean;
  bypass: string[];
  /** Desktop per-process bypass (tun.bypass_processes), e.g. "firefox.exe". */
  bypass_processes: string[];
  bypass_apps: string[];
  bypass_services: string[];
  bypass_mode: AppBypassMode;
  bypass_lan: boolean;
  bridges_enabled: boolean;
  bridges_mode: "auto" | "manual";
  bridges_selected: string | null;
  bridges_include_builtin: boolean;
  bridge_lines: string[];
  bridges_auto_update: boolean;
  bridges_monitor: boolean;
  bridges_fetch_relays: boolean;
  bridges_update_interval_s: number;
  bridges_monitor_interval_s: number;
  bridges_max_fresh: number;
  bridges_top_n: number;
  bridges_startup_probe_limit: number;
  bridges_fetch_country: string | null;
  backend: "auto" | "tor" | "aether" | "psiphon" | "subscription" | "lantern" | "xray" | "sing-box" | "proton" | "dns-tunnel" | "chain";
  chain: string[];
  aether_mode: "aether" | "aether-tor" | "tor-aether";
  aether_protocol: "masque" | "wg" | "gool" | "mim";
  aether_scan: "turbo" | "balanced" | "thorough" | "verified" | "ironclad";
  aether_ip: "v4" | "v6" | "dual";
  aether_noize:
    | "default"
    | "off"
    | "light"
    | "firewall"
    | "balanced"
    | "gfw"
    | "aggressive";
  aether_h2: boolean;
  aether_fragment: boolean;
  aether_quick_reconnect: boolean;
  psiphon_region: string;
  psiphon_protocol: string;
  psiphon_aggressive: boolean;
  aether_peer: string | null;
  aether_exit_loc: string | null;
  /** Preferred Lantern exit country; null means Smart Location. */
  lantern_country: string | null;
  dns_provider: "masterdns" | "stormdns" | "dnstt" | "vaydns" | "soar";
  dns_domain: string;
  dns_pubkey: string;
  dns_resolvers: string;
  dns_encryption:
    | "none"
    | "xor"
    | "chacha20"
    | "aes-128-gcm"
    | "aes-192-gcm"
    | "aes-256-gcm";
  dns_key: string;
  dns_transport: "auto" | "on" | "only" | "off";
  dns_discovery: boolean;
  dns_country: string | null;
}

export interface VerifiedResolver {
  ip: string;
  port: number;
  latency_ms: number;
  country?: string | null;
  reliability?: number;
  sources?: string[];
  score?: number;
}

export interface VerifiedResolvers {
  schema: string;
  generated_at: string;
  next_refresh_minutes?: number;
  seed?: boolean;
  verified: VerifiedResolver[];
}

/** One country Lantern offered on the last connection. */
export interface LanternLocation {
  country_code: string;
  country?: string;
  cities?: string[];
}

export type Counters = {
  name: string;
  rx: number;
  tx: number;
  packets: number;
  packetStats?: boolean;
  dropped?: number;
  sampledAt?: number;
  counterId?: number;
  tunnel?: boolean;
  available?: boolean;
};
export type LinkInfo = Partial<Counters> & {name: string; label: string; primary:boolean; metered?:boolean; validated?:boolean};

export interface UiState {
  lockdown?: boolean | null;
  guarded?: boolean | null;
  /** Paused with the TUN removed: traffic is direct and unprotected. */
  direct?: boolean | null;
  /** Android Private DNS mode (hostname can override the VPN resolver). */
  privateDns?: string | null;
  privateDnsSpecifier?: string | null;
  trafficPaused?: boolean;
  sounds?: boolean;
  engine: EngineState;
  managed: boolean;
  snapshot: Snapshot | null;
  logs: string[];
  config_path: string;
  settings: Settings;
  error: string | null;
  version: string;
  binary_path: string | null;
  demo: boolean;
  mobile: boolean;
  platform: Platform;
  elevated?: boolean;
  autoConnect?: boolean;
  network?: (Counters & {interfaces?: LinkInfo[]}) | null;
  streams?: string[] | null;
}

export interface ExitCheck {
  ip: string;
  is_tor: boolean;
  latency_ms: number;
}

export type Busy = null | "start" | "stop" | "save" | "test";

export interface UpdateHistoryItem {
  tag: string;
  name?: string;
  published_at?: string;
  url?: string;
  notes?: string;
  current?: boolean;
}

export interface UpdateInfo {
  tag: string;
  available: boolean;
  current?: string;
  file: string;
  kind?: string;
  digest?: string;
  size?: number;
  name?: string;
  url?: string;
  published_at?: string;
  notes?: string;
  history?: UpdateHistoryItem[];
}

export interface UpdateProgress {
  stage: string;
  downloaded?: number;
  total?: number;
  percent?: number;
  speed_bps?: number;
  resumed_from?: number;
  restarted?: boolean;
}

export interface PendingDownload {
  tag: string;
  file: string;
  downloaded: number;
  total: number;
}
