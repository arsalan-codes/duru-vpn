import { desktopCounters } from "./traffic";
import { tr } from "./i18n.ts";
import { normalizePlatform, trafficPausedFrom } from "./platform";
import { version as appVersion } from "../package.json";
import type {
  BridgeEntry,
  BridgeReport,
  ExitCheck,
  InstalledAppsResponse,
  LanternLocation,
  Settings,
  ShareStatus,
  Snapshot,
  UiState,
  UpdateProgress,
  VerifiedResolvers,
} from "./types";

/**
 * Tiny backend abstraction. Inside Tauri this calls the Rust commands; in a
 * plain browser it serves a simulated engine so the UI can be developed and
 * reviewed without a running daemon.
 */
export interface Backend {
  getState(includeLogs?: boolean): Promise<UiState>;
  startEngine(): Promise<void>;
  stopEngine(): Promise<void>;
  saveSettings(settings: Settings): Promise<void>;
  lossCheck(): Promise<boolean[]>;
  speedCheck(): Promise<number>;
  exitCheck(): Promise<ExitCheck>;
  protonProfileReady(): Promise<boolean>;
  importProtonProfile(profile: string): Promise<void>;
  psiphonProfileReady(): Promise<boolean>;
  lanternLocations(): Promise<LanternLocation[]>;
  verifiedResolvers(force?: boolean): Promise<VerifiedResolvers>;
  importPsiphonProfile(profile: string, serverList: string): Promise<void>;
  clearLogs(): Promise<void>;
  openConfig(): Promise<void>;
  bridgesReport(): Promise<BridgeReport>;
  bridgesProbe(): Promise<BridgeReport>;
  bridgesUpdate(): Promise<BridgeReport>;
  installedApps(): Promise<InstalledAppsResponse>;
  pauseVpn(): Promise<void>;
  /** Pause direct/unprotected for 5 minutes on every platform, then
   * auto-resume (cancellable by Resume, indefinite Pause, or
   * Disconnect). Android lockdown stays fail-closed instead. */
  pauseVpn5Min(): Promise<void>;
  resumeVpn(): Promise<void>;
  shareStatus(): Promise<ShareStatus>;
}

export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function call<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

/** Invoke a native command; browser previews have no engine backend. */
// Browser-preview subscription catalog so the subscription cards can
// be reviewed without a native backend.
let mockCatalog: Record<string, unknown> | null = null;
function mockServerLibrary(args: Record<string, unknown>): unknown {
  const now = Math.floor(Date.now() / 1000);
  if (!mockCatalog) {
    mockCatalog = {
      automatic: true,
      revision: 1,
      active: [0, 0],
      fallback: false,
      samples: [
        { id: [0, 0], ping: 42, latency: 68, score: 60, time: now },
        { id: [0, 1], ping: 88, latency: 120, score: 110, time: now },
        { id: [1, 0], ping: 55, latency: 80, score: 72, time: now },
      ],
      health: [
        { id: [0, 0], status: "healthy", reason: null, last_ok: now, last_fail: 0, next_test_at: now + 600, time: now, ping: 42, latency: 68, score: 60 },
        { id: [0, 1], status: "slow", reason: null, last_ok: now, last_fail: 0, next_test_at: now + 600, time: now, ping: 88, latency: 120, score: 110 },
        { id: [0, 2], status: "suspended", reason: "tcp", last_ok: now - 86400, last_fail: now - 600, next_test_at: now + 3600, time: now, ping: null, latency: null, score: 999 },
        { id: [1, 0], status: "healthy", reason: null, last_ok: now, last_fail: 0, next_test_at: now + 600, time: now, ping: 55, latency: 80, score: 72 },
      ],
      feeds: [
        {
          names: ["Frankfurt · Hysteria2", "Amsterdam · Reality", "Old server"],
          cores: ["sing-box", "xray", "xray"],
          protocols: ["hysteria2", "vless", "trojan"],
          skipped: 1,
          remote: true,
          title: "اشتراک اصلی",
          updated_at: now - 3600,
          update_interval_h: 12,
          support_url: null,
          web_page_url: "https://example.com/account",
          usage: {
            upload: 2_147_483_648,
            download: 38_654_705_664,
            total: 53_687_091_200,
            expire: now + 12 * 86400,
          },
        },
        {
          names: ["WireGuard home"],
          cores: ["sing-box"],
          protocols: ["wireguard"],
          skipped: 0,
          remote: false,
          title: null,
          updated_at: now - 2 * 86400,
          usage: null,
        },
      ],
    };
  }
  const action = String(args.action ?? "list");
  const at = (args.at as number[]) ?? [0, 0];
  const feeds = mockCatalog.feeds as Record<string, unknown>[];
  if (action === "probe_round" || action === "probe_one") {
    return {
      samples: mockCatalog.samples,
      health: mockCatalog.health,
      tested: 0,
      remaining: 0,
      outage: false,
      paused: false,
    };
  }
  if (action === "rename" && feeds[at[0]]) feeds[at[0]].title = String(args.input ?? "");
  if (action === "remove") feeds.splice(at[0], 1);
  if (action === "refresh" || action === "refresh_all") {
    for (const feed of feeds) if (feed.remote) feed.updated_at = now;
  }
  if (action === "select") {
    mockCatalog.active = at;
    mockCatalog.automatic = false;
  }
  if (action === "automatic") {
    mockCatalog.automatic = args.input === "inherit" ? null : args.input === "true";
  }
  if (action !== "list") {
    mockCatalog.revision = Number(mockCatalog.revision ?? 1) + 1;
  }
  return structuredClone(mockCatalog);
}

export async function native<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  if (!isTauri) {
    if (command === "server_library") return mockServerLibrary(args) as T;
    if (command === "update_download_state") {
      return (new URLSearchParams(window.location.search).get("pending") === "1"
        ? {
            tag: "v0.9.13-1",
            file: "duru-vpn-0.9.13-arm64-v8a.apk",
            downloaded: 62_914_560,
            total: 115_343_360,
          }
        : null) as T;
    }
    if (command === "pause_update" || command === "cancel_update") {
      return undefined as T;
    }
    throw Error("Open Duru VPN on Android, Linux or Windows to use this feature.");
  }
  return call<T>(command, args);
}

/** Subscribe to updater download/install progress emitted by the backend. */
export async function onUpdateProgress(
  handler: (progress: UpdateProgress) => void,
): Promise<() => void> {
  if (!isTauri) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<UpdateProgress>("update-progress", (event) =>
    handler(event.payload),
  );
}

export async function minimizeWindow(): Promise<void> {
  if (!isTauri) return;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  await getCurrentWindow().minimize();
}

export async function toggleMaximizeWindow(): Promise<void> {
  if (!isTauri) return;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  await getCurrentWindow().toggleMaximize();
}

export async function closeWindow(): Promise<void> {
  if (!isTauri) return;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  await getCurrentWindow().close();
}

export async function deferWindowClose(shouldDefer: () => boolean): Promise<() => void> {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow().onCloseRequested((event) => {
    if (shouldDefer()) event.preventDefault();
  });
}

/**
 * Auto-resume deadline (epoch ms) for a desktop timed pause, mirrored
 * from the backend `pauseResumeAt` state field. It lives outside
 * UiState because that type is shared with Android, which has no
 * desktop pause timer. Null for indefinite pause or when resumed.
 */
let pauseResumeAtMs: number | null = null;

export function pauseResumeAt(): number | null {
  return pauseResumeAtMs;
}

let mobileKnown = false;
let mobileAttachError: string | null = null;
/// Incremented by every start/stop so stale readiness/VPN attach tasks exit.
let attachEpoch = 0;
/// Epoch of the latest start request, or 0 after an explicit stop. Lets a
/// stale attach tell a user stop apart from being superseded by a newer start.
let latestStartEpoch = 0;
let attachedEpoch = 0;
/// In-flight `start_engine` call; stop waits for it so command order is safe.
let pendingEngineStart: Promise<void> | null = null;

const tauriBackend: Backend = {
  async getState(includeLogs = false) {
    const epoch = attachEpoch;
    const state = await call<UiState>("get_state", { includeLogs });
    state.platform = normalizePlatform(state.platform, state.mobile);
    state.mobile = state.platform === "android";
    state.settings = { ...state.settings, bypass_processes: state.settings.bypass_processes ?? [] };
    mobileKnown = state.mobile;
    if (!state.mobile) {
      state.trafficPaused = trafficPausedFrom(state.snapshot, state.trafficPaused);
      const deadline = (state as { pauseResumeAt?: number | null }).pauseResumeAt;
      pauseResumeAtMs = state.trafficPaused && deadline ? deadline : null;
      state.network = desktopCounters(state.network, state.snapshot?.tun, performance.now());
      return state;
    }
    const vpn = await vpnStatus().catch(() => null);
    state.network = vpn?.network;
    state.lockdown = vpn?.lockdown;
    state.guarded = vpn?.guarded;
    state.direct = vpn?.direct;
    state.privateDns = vpn?.privateDns ?? null;
    state.privateDnsSpecifier = vpn?.privateDnsSpecifier ?? null;
    state.trafficPaused = vpn?.running && vpn.paused;
    pauseResumeAtMs =
      state.trafficPaused && vpn?.resumeInMs
        ? Date.now() + vpn.resumeInMs
        : null;
    state.sounds = vpn?.sounds;
    if (epoch === attachEpoch && vpn?.running && (state.engine === "stopped" || state.engine === "error")) {
      // The engine died or was stopped while the tunnel was still up. Remove
      // the tunnel instead of black-holing every app's traffic.
      void call<VpnStatus>("vpn_stop").catch(() => undefined);
    }
    if (
      epoch === attachEpoch && epoch !== 0 && attachedEpoch === epoch &&
      vpn && !vpn.running && state.managed && !vpn.stopping
    ) {
      attachedEpoch = 0;
      mobileAttachError = vpn.error || tr("Android disconnected the VPN");
      void stopSystemVpn()
        .catch(() => undefined)
        .then(async () => {
          if (epoch === attachEpoch) await call<void>("stop_engine");
        })
        .catch(() => undefined);
    }
    if (state.snapshot) {
      const active = Boolean(vpn?.running);
      state.snapshot = {
        ...state.snapshot,
        tun: {
          ...state.snapshot.tun,
          enabled: true,
          active,
          name: active ? "Android VPN" : "",
          kill_switch: vpn?.lockdown === true,
          dns: active ? vpn?.dns ?? "" : "",
        },
      };
    }
    if (state.engine === "running" && !vpn?.running) state.engine = "starting";
    if (!state.error) {
      if (mobileAttachError) state.error = mobileAttachError;
      else if (vpn?.error) state.error = vpn.error;
    }
    return state;
  },
  async startEngine() {
    pauseResumeAtMs = null;
    const epoch = ++attachEpoch;
    latestStartEpoch = epoch;
    mobileAttachError = null;
    const starting = call<void>("start_engine");
    pendingEngineStart = starting;
    try {
      await starting;
    } finally {
      if (pendingEngineStart === starting) pendingEngineStart = null;
    }
    if (!mobileKnown) return;
    if (epoch !== attachEpoch || latestStartEpoch === 0) return;
    // Never hold the UI's start action behind Tor bootstrap or the Android
    // permission dialog: attach the VPN in a cancellable background task.
    void attachSystemVpn(epoch);
  },
  async stopEngine() {
    pauseResumeAtMs = null;
    attachEpoch += 1;
    latestStartEpoch = 0;
    mobileAttachError = null;
    const starting = pendingEngineStart;
    if (starting) await starting.catch(() => undefined);
    if (mobileKnown) {
      // Tear down the system tunnel and the engine concurrently so a slow
      // engine shutdown never leaves the VPN up (and vice versa).
      const [vpnResult, engineResult] = await Promise.allSettled([
        stopSystemVpn(),
        stopEngineCommand(),
      ]);
      if (engineResult.status === "rejected") throw engineResult.reason;
      if (vpnResult.status === "rejected") throw vpnResult.reason;
    } else {
      await call<void>("stop_engine");
    }
  },
  saveSettings: (settings) => call<void>("save_settings", { settings }),
  lossCheck: () => call<boolean[]>("loss_check"),
  speedCheck: () => call<number>("speed_check"),
  exitCheck: () => call<ExitCheck>("exit_check"),
  protonProfileReady: () => call<boolean>("proton_profile_ready"),
  importProtonProfile: profile => call<void>("import_proton_profile", { profile }),
  psiphonProfileReady: () => call<boolean>("psiphon_profile_ready"),
  lanternLocations: () => call<LanternLocation[]>("lantern_locations"),
  verifiedResolvers: (force) => call<VerifiedResolvers>("verified_resolvers", { force }),
  importPsiphonProfile: (profile, serverList) => call<void>("import_psiphon_profile", { profile, serverList }),
  clearLogs: () => call<void>("clear_logs"),
  openConfig: () => call<void>("open_config"),
  bridgesReport: () => call<BridgeReport>("bridges_report"),
  bridgesProbe: () => call<BridgeReport>("bridges_probe"),
  bridgesUpdate: () => call<BridgeReport>("bridges_update"),
  installedApps: () => call<InstalledAppsResponse>("list_installed_apps"),
  // Desktop pause/resume goes through the same vpn_control command; the
  // backend writes/removes the pause flag the engine polls. Pause is
  // direct and unprotected with the engine warm; pause5 additionally
  // arms the backend auto-resume timer.
  pauseVpn: async () => {
    await call("vpn_control", { action: "pause" });
    pauseResumeAtMs = null;
  },
  pauseVpn5Min: async () => {
    const result = await call<{ pauseResumeAt?: number | null }>("vpn_control", {
      action: "pause5",
    });
    pauseResumeAtMs = result?.pauseResumeAt ?? Date.now() + 5 * 60_000;
  },
  resumeVpn: async () => {
    await call("vpn_control", { action: "resume" });
    pauseResumeAtMs = null;
  },
  shareStatus: () => call<ShareStatus>("share_status"),
};

interface VpnStatus {
  lockdown?: boolean | null;
  guarded?: boolean | null;
  direct?: boolean | null;
  /** Android Private DNS mode: off | opportunistic | hostname. */
  privateDns?: string | null;
  privateDnsSpecifier?: string | null;
  resumeInMs?: number;
  dns?: string;
  paused?: boolean;
  sounds?: boolean;
  network?: UiState["network"];
  running: boolean;
  stopping?: boolean;
  error?: string | null;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

async function vpnStatus(): Promise<VpnStatus> {
  return call<VpnStatus>("vpn_status");
}

function errorMessage(error: unknown): string {
  const text =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : String(error);
  return text.replace(/^Error:\s*/i, "").trim() || "unknown error";
}

/** Wait for the embedded Android engine to finish bootstrapping. */
async function waitForTor(epoch: number, timeoutMs = 240_000): Promise<void> {
  let deadline = Date.now() + timeoutMs;
  while (true) {
    if (epoch !== attachEpoch || latestStartEpoch === 0) {
      throw new Error("cancelled");
    }
    const state = await call<UiState>("get_state");
    if (epoch !== attachEpoch || latestStartEpoch === 0) {
      throw new Error("cancelled");
    }
    if (state.snapshot?.state === "ready") return;
    if (state.snapshot?.state === "paused") deadline = Date.now() + timeoutMs;
    if (state.engine === "error" || state.engine === "stopped") {
      throw new Error(state.error ?? "the engine stopped while starting");
    }
    if (Date.now() >= deadline) break;
    await sleep(800);
  }
  throw new Error("timed out waiting for the engine to become ready");
}

async function startSystemVpn(epoch: number): Promise<void> {
  const cancelled = () => epoch !== attachEpoch || latestStartEpoch === 0;
  let status = await call<VpnStatus>("vpn_start");
  if (cancelled()) throw new Error("cancelled");
  if (status.error) throw new Error(status.error);
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    if (cancelled()) throw new Error("cancelled");
    if (status.running) return;
    await sleep(400);
    if (cancelled()) throw new Error("cancelled");
    status = await vpnStatus();
    if (status.error) throw new Error(status.error);
  }
  throw new Error("the system VPN did not start");
}

async function stopSystemVpn(): Promise<void> {
  let status = await call<VpnStatus>("vpn_stop");
  const deadline = Date.now() + 12_000;
  let nextNudge = Date.now() + 1_500;
  while (status.running || status.stopping) {
    if (Date.now() >= deadline) throw new Error("Android VPN is still stopping");
    await sleep(100);
    status = await vpnStatus();
    if ((status.running || status.stopping) && Date.now() >= nextNudge) {
      // The service can miss the first stop request during a lifecycle race;
      // nudge it again while the teardown is still in progress.
      nextNudge = Date.now() + 1_500;
      status = await call<VpnStatus>("vpn_stop");
    }
  }
}

/** Retry the in-process engine stop while a previous teardown settles. */
async function stopEngineCommand(): Promise<void> {
  const deadline = Date.now() + 20_000;
  for (;;) {
    try {
      await call<void>("stop_engine");
      return;
    } catch (error) {
      const text = errorMessage(error).toLowerCase();
      if (!text.includes("still stopping") || Date.now() >= deadline) throw error;
      await sleep(250);
    }
  }
}

/** Background, epoch-tracked Tor readiness + Android VPN attachment. */
async function attachSystemVpn(epoch: number): Promise<void> {
  const stale = () => epoch !== attachEpoch;
  try {
    await waitForTor(epoch);
    if (stale()) throw new Error("cancelled");
    await startSystemVpn(epoch);
    if (!stale()) attachedEpoch = epoch;
  } catch (error) {
    if (stale()) return;
    // Never leave Tor running when the system tunnel could not be built.
    mobileAttachError = errorMessage(error);
    await stopSystemVpn().catch(() => undefined);
    // A stop or newer start may have happened while the tunnel was torn
    // down; only stop the engine if this failed start still owns it.
    if (epoch === attachEpoch) {
      await call<void>("stop_engine").catch(() => undefined);
    }
  }
}

// ---------------------------------------------------------------------------
// Simulated backend (browser preview only)
// ---------------------------------------------------------------------------

const defaultSettings: Settings = {
  lanes: 4,
  connect_mode: "optimistic",
  connect_timeout_s: 20,
  connect_attempts: 2,
  prewarm: true,
  exit_country: null,
  socks_listen: "127.0.0.1:19050",
  share_enabled: false,
  share_port: 19051,
  share_username: "duru",
  share_password: "",
  log_targets: false,
  tun_enabled: false,
  tun_kill_switch: true,
  tun_dns: "virtual",
  tun_dns_addr: "8.8.8.8",
  ip_leak_protection: true,
  bypass_enabled: true,
  bypass_lan: true,
  bypass: [],
  bypass_processes: [],
  bypass_apps: [],
  bypass_services: [],
  bypass_mode: "exclude",
  bridges_enabled: false,
  bridges_mode: "auto",
  bridges_selected: null,
  bridges_include_builtin: true,
  bridge_lines: [],
  bridges_auto_update: true,
  bridges_monitor: true,
  bridges_fetch_relays: true,
  bridges_update_interval_s: 86400,
  bridges_monitor_interval_s: 1200,
  bridges_max_fresh: 24,
  bridges_top_n: 3,
  bridges_startup_probe_limit: 0,
  bridges_fetch_country: null,
  backend: "auto",
  chain: [],
  aether_mode: "aether",
  aether_protocol: "masque",
  aether_scan: "balanced",
  aether_ip: "v4",
  aether_noize: "default",
  aether_h2: false,
  aether_fragment: false,
  aether_quick_reconnect: true,
  psiphon_region: "",
  psiphon_protocol: "auto",
  psiphon_aggressive: false,
  aether_peer: null,
  aether_exit_loc: null,
  lantern_country: null,
  dns_provider: "masterdns",
  dns_domain: "",
  dns_pubkey: "",
  dns_resolvers: "",
  dns_encryption: "chacha20",
  dns_key: "",
  dns_transport: "auto",
  dns_discovery: false,
  dns_country: null,
};

const BUILTIN_BRIDGE_LINES = [
  "Bridge obfs4 212.83.43.95:443 BFE712113A72899AD685764B211FACD30FF52C31 cert=ayq0XzCwhpdysn5o0EyDUbmSOx3X/oTEbzDMvczHOdBJKlvIdHHLJGkZARtT4dcBFArPPg iat-mode=1",
  "Bridge obfs4 37.218.245.14:38224 D9A82D2F9C2F65A18407B1D2B764F130847F8B5D cert=bjRaMrr1BRiAW8IE9U5z27fQaYgOhX1UCmOpg2pFpoMvo6ZgQMzLsaTzzQNTlm7hNcb+Sg iat-mode=0",
  "Bridge obfs4 209.148.46.65:443 74FAD13168806246602538555B5521A0383A1875 cert=ssH+9rP8dG2NLDN2XuFw63hIO/9MNNinLmxQDpVa+7kTOa9/m+tGWT1SmSYpQ9uTBGa6Hw iat-mode=0",
  "Bridge snowflake 192.0.2.3:80 2B280B23E1107BB62ABFC40DDCC8824814F80A72 fingerprint=2B280B23E1107BB62ABFC40DDCC8824814F80A72 url=https://1098762253.rsc.cdn77.org/ fronts=app.datapacket.com,www.datapacket.com",
];

let mockProbed = false;
let mockProtonProfile = false;
let mockPsiphonProfile = true;

const nowSec = () => Math.floor(Date.now() / 1000);
const iso = (epoch: number) => new Date(epoch * 1000).toISOString();

let mockSettings: Settings = { ...defaultSettings };
let mockRunning = false;
let mockPaused = false;
let mockBooting = false;
let mockBootAt: number | null = null;
let mockStartedAt = 0;
let mockLogs: string[] = [];
let mockPid = 4242;

function mockBridgeReport(): BridgeReport {
  const custom: BridgeEntry[] = mockSettings.bridge_lines
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const parts = line.split(/\s+/);
      const transport = parts[1]?.includes(":") ? "direct" : parts[1] ?? "direct";
      return {
        line,
        transport,
        address: parts.find((token) => token.includes(":")) ?? "",
        source: "user" as const,
        available: true,
        score: mockProbed ? 63 : null,
        last_ok: mockProbed ? true : null,
        bootstrap_ms: mockProbed ? 14200 : null,
        latency_ms: mockProbed ? 380 : null,
        error: null,
        probed_at: mockProbed ? nowSec() : null,
        chosen: false,
      };
    });
  const builtin: BridgeEntry[] = BUILTIN_BRIDGE_LINES.map((line, index) => {
    const parts = line.split(/\s+/);
    const ok = mockProbed && index !== 3;
    return {
      line,
      transport: parts[1],
      address: parts[2],
      source: "builtin" as const,
      available: true,
      score: mockProbed ? (ok ? [71, 58, 44, 0][index] ?? 30 : 0) : null,
      last_ok: mockProbed ? ok : null,
      bootstrap_ms: mockProbed && ok ? [12900, 18300, 24600, 0][index] ?? null : null,
      latency_ms: mockProbed && ok ? [410, 520, 690, 0][index] || null : null,
      error: mockProbed && !ok ? "bootstrap timed out after 90s" : null,
      probed_at: mockProbed ? nowSec() : null,
      chosen: false,
    };
  });
  const entries = [...custom, ...builtin];
  const tier = (e: BridgeEntry) => (e.last_ok === true ? 0 : e.last_ok === null ? 1 : 2);
  const sorted = [...entries].sort(
    (a, b) => tier(a) - tier(b) || (b.score ?? 0) - (a.score ?? 0),
  );
  const chosen =
    mockSettings.bridges_mode === "manual" && mockSettings.bridges_selected
      ? new Set([mockSettings.bridges_selected])
      : new Set(
          sorted
            .filter((e) => e.last_ok !== false)
            .slice(0, 3)
            .map((e) => e.line),
        );
  for (const entry of sorted) entry.chosen = chosen.has(entry.line);
  return {
    enabled: mockSettings.bridges_enabled,
    mode: mockSettings.bridges_mode,
    selected: mockSettings.bridges_selected,
    include_builtin: mockSettings.bridges_include_builtin,
    fresh: mockProbed ? 6 : 0,
    feed_at: mockProbed ? nowSec() - 42 : 0,
    feed_source: mockProbed ? "bridgedb+onionoo" : "",
    feed_country: mockProbed ? "IR" : null,
    feed_error: null,
    monitor_at: mockProbed ? nowSec() - 15 : 0,
    monitor_rounds: mockProbed ? 2 : 0,
    auto_update: mockSettings.bridges_auto_update,
    monitor: mockSettings.bridges_monitor,
    fetch_relays: mockSettings.bridges_fetch_relays,
    update_interval_s: mockSettings.bridges_update_interval_s,
    monitor_interval_s: mockSettings.bridges_monitor_interval_s,
    max_fresh: mockSettings.bridges_max_fresh,
    top_n: mockSettings.bridges_top_n,
    startup_probe_limit: mockSettings.bridges_startup_probe_limit,
    entries: sorted,
  };
}

function mockSnapshot(): Snapshot | null {
  if (!mockRunning) return null;
  const bridgesActive = mockSettings.bridges_enabled && mockRunning && !mockBooting;
  return {
    version: appVersion,
    pid: mockPid,
    running: true,
    state: mockBooting ? "bootstrapping" : "ready",
    phase: mockBooting
      ? mockSettings.tun_enabled
        ? "installing_tun"
        : "bootstrapping"
      : "connected",
    started_at: mockStartedAt,
    updated_at: nowSec(),
    bootstrap_fraction: mockBooting ? 0.42 : 1,
    bootstrap_ready: !mockBooting,
    blocked: false,
    blocked_reason: null,
    paused: mockPaused,
    mode: mockSettings.connect_mode,
    backend: mockSettings.backend === "auto" ? "tor" : mockSettings.backend,
    aether_mode: mockSettings.backend === "aether" ? mockSettings.aether_mode : mockSettings.backend === "chain" ? mockSettings.chain.join(" → ") : null,
    lanes: mockSettings.lanes,
    socks: mockSettings.socks_listen,
    tun: {
      enabled: mockSettings.tun_enabled,
      active: mockSettings.tun_enabled && mockRunning && !mockBooting,
      name: mockSettings.tun_enabled ? "duru0" : "",
      kill_switch:
        mockSettings.tun_enabled &&
        mockSettings.tun_kill_switch &&
        mockRunning &&
        !mockBooting,
      dns: mockSettings.tun_enabled ? mockSettings.tun_dns : "",
    },
    bridges: {
      enabled: mockSettings.bridges_enabled,
      mode: mockSettings.bridges_enabled ? mockSettings.bridges_mode : "",
      active: bridgesActive,
      count: !bridgesActive
        ? 0
        : mockSettings.bridges_mode === "manual"
          ? 1
          : 3,
      transports: bridgesActive
        ? mockSettings.bridges_mode === "manual"
          ? ["manual"]
          : ["obfs4"]
        : [],
      summary: bridgesActive
        ? `${mockSettings.bridges_mode} (obfs4, ${
            mockSettings.bridges_mode === "manual" ? 1 : 3
          } bridge(s))`
        : "",
      fresh: mockProbed ? 6 : 0,
      feed_at: mockProbed ? nowSec() - 42 : 0,
      feed_source: mockProbed ? "bridgedb+onionoo" : "",
      feed_country: mockProbed ? "IR" : null,
      feed_error: null,
      monitor_at: mockProbed ? nowSec() - 15 : 0,
      monitor_interval_s: mockSettings.bridges_monitor_interval_s,
    },
  };
}


function mockState(): UiState {
  // Browser preview only: ?mobile=1 previews Android, &lockdown=1 its
  // fail-closed pause, so both pause presentations can be checked.
  const preview = new URLSearchParams(window.location.search);
  const previewMobile = preview.get("mobile") === "1";
  const previewLockdown = previewMobile && preview.get("lockdown") === "1";
  return {
    engine: !mockRunning
      ? "stopped"
      : mockBooting
        ? "starting"
        : "running",
    managed: true,
    snapshot: mockSnapshot(),
    streams: mockRunning ? ["demo1","demo2"] : [],
    network: {
      name:"wlan0", rx:nowSec()*52170, tx:nowSec()*8250, packets:nowSec()*40,
      interfaces:[{name:"wlan0",label:"Wi-Fi",primary:true},{name:"rmnet0",label:"Cellular",primary:false,metered:true}],
    },
    logs: [...mockLogs],
    config_path: "examples/duru-vpn.toml",
    settings: { ...mockSettings },
    error: null,
    version: appVersion,
    binary_path: "target/debug/duru-vpn",
    demo: true,
    mobile: previewMobile,
    platform: previewMobile ? "android" : "linux",
    lockdown: previewMobile ? previewLockdown : null,
    trafficPaused: mockRunning && mockPaused,
    direct: mockRunning && mockPaused && !previewLockdown,
  };
}

const wait = (ms: number) =>
  new Promise<void>((resolve) => window.setTimeout(resolve, ms));

function pushLog(message: string) {
  mockLogs.push(`${iso(nowSec())}  INFO ${message}`);
}

const mockBackend: Backend = {
  async getState() {
    // A timed mock pause auto-resumes at its deadline, like the
    // desktop backend timer.
    if (mockPaused && pauseResumeAtMs && Date.now() >= pauseResumeAtMs) {
      mockPaused = false;
      pauseResumeAtMs = null;
    }
    // Finish the simulated bootstrap after a short delay.
    if (mockBooting && mockBootAt !== null && Date.now() - mockBootAt > 5200) {
      mockBooting = false;
      mockBootAt = null;
      pushLog("duru-vpn: Tor is ready fraction=1.0");
      pushLog(
        `duru-vpn: SOCKS5 listener ready listen=${mockSettings.socks_listen} lanes=${mockSettings.lanes} mode=Optimistic`,
      );
      pushLog("duru-vpn: lane prewarmed lane=0");
    }
    return mockState();
  },
  async startEngine() {
    if (mockRunning) return;
    mockPid = Math.floor(2000 + Math.random() * 7000);
    mockRunning = true;
    mockBooting = true;
    mockBootAt = Date.now();
    mockStartedAt = nowSec();
    pushLog("duru-vpn-ui: engine starting");
    pushLog("duru-vpn: bootstrapping Tor (this can take a while)");
  },
  async stopEngine() {
    pauseResumeAtMs = null;
    if (!mockRunning) return;
    mockRunning = false;
    mockPaused = false;
    mockBooting = false;
    mockBootAt = null;
    pushLog("duru-vpn-ui: engine stopped");
  },
  async saveSettings(settings) {
    await wait(260);
    mockSettings = { ...settings };
    pushLog("duru-vpn-ui: settings saved");
  },
  async lossCheck() { return Array.from({length:10},(_,i)=>i!==4); },
  async speedCheck() { return 12.4; },
  async exitCheck() {
    await wait(1100);
    if (!mockRunning || mockBooting) throw new Error("the engine is not ready yet");
    return {
      ip: mockSettings.backend === "psiphon" ? "192.0.2.4" : "185.220.101.34",
      is_tor: mockSettings.backend === "chain" ? mockSettings.chain.at(-1) === "tor" : ["auto","tor"].includes(mockSettings.backend),
      latency_ms: 428,
    };
  },
  async protonProfileReady() { return mockProtonProfile; },
  async importProtonProfile(profile) {
    if (!profile.includes("[Interface]") || !profile.includes("[Peer]") || !profile.includes("PrivateKey")) {
      throw new Error(tr("Expected a Proton WireGuard profile"));
    }
    mockProtonProfile = true;
  },
  async psiphonProfileReady() {
    return mockPsiphonProfile;
  },
  async lanternLocations() {
    // Simulated cache so the picker can be reviewed in a browser.
    return [
      { country_code: "DE", country: "Germany", cities: ["Berlin", "Frankfurt"] },
      { country_code: "NL", country: "Netherlands", cities: ["Amsterdam"] },
      { country_code: "US", country: "United States", cities: ["New York"] },
    ];
  },
  async verifiedResolvers() {
    return {
      schema: "duru.resolvers.v1",
      generated_at: new Date().toISOString(),
      next_refresh_minutes: 120,
      verified: [
        { ip: "1.1.1.1", port: 53, latency_ms: 24, country: "AU", reliability: 1, sources: ["curated"], score: 24 },
        { ip: "8.8.8.8", port: 53, latency_ms: 31, country: "US", reliability: 1, sources: ["curated"], score: 31 },
        { ip: "9.9.9.9", port: 53, latency_ms: 42, country: "CH", reliability: 1, sources: ["curated"], score: 42 },
        { ip: "217.218.155.155", port: 53, latency_ms: 176, country: "IR", reliability: 1, sources: ["public_dns"], score: 176 },
        { ip: "194.225.152.12", port: 53, latency_ms: 182, country: "IR", reliability: 1, sources: ["public_dns"], score: 182 },
        { ip: "2.188.21.100", port: 53, latency_ms: 190, country: "IR", reliability: 0.95, sources: ["ir_throne"], score: 202 },
      ] as VerifiedResolvers["verified"],
    };
  },
  async importPsiphonProfile(profile) {
    const config = JSON.parse(profile);
    if (!config?.PropagationChannelId || !config?.SponsorId) throw new Error("Invalid Psiphon profile");
    mockPsiphonProfile = true;
  },
  async clearLogs() {
    mockLogs = [];
  },
  async openConfig() {
    pushLog("duru-vpn-ui: open config is only available in the desktop app");
  },
  async bridgesReport() {
    return mockBridgeReport();
  },
  async bridgesProbe() {
    await wait(2600);
    mockProbed = true;
    pushLog("duru-vpn: probed 4 bridge candidate(s), 3 working");
    return mockBridgeReport();
  },
  async bridgesUpdate() {
    await wait(1400);
    mockProbed = false;
    pushLog("duru-vpn: fetched 6 fresh bridge(s) from bridgedb+onionoo (IR)");
    return mockBridgeReport();
  },
  async installedApps() {
    await wait(220);
    return {
      supported: true,
      apps: [
        { package: "org.telegram.messenger", label: "Telegram", system: false, icon: "" },
        { package: "org.mozilla.firefox", label: "Firefox", system: false, icon: "" },
        { package: "com.spotify.music", label: "Spotify", system: false, icon: "" },
        { package: "com.example.bank", label: "Bank", system: false, icon: "" },
        { package: "com.example.notes", label: "Notes", system: false, icon: "" },
        { package: "com.android.settings", label: "Settings", system: true, icon: "" },
      ],
    };
  },
  async pauseVpn() {
    if (mockRunning) mockPaused = true;
    pauseResumeAtMs = null;
  },
  async pauseVpn5Min() {
    if (mockRunning) mockPaused = true;
    pauseResumeAtMs = mockRunning ? Date.now() + 5 * 60_000 : null;
  },
  async resumeVpn() {
    mockPaused = false;
    pauseResumeAtMs = null;
  },
  async shareStatus() {
    return {
      active: Boolean(mockSettings.share_enabled && mockRunning && !mockBooting),
      port: mockSettings.share_enabled && mockRunning && !mockBooting ? mockSettings.share_port : null,
      clients: 0,
      error: null,
      addresses: [
        { interface: "wlan0", address: "192.168.1.42", label: "Wi-Fi", primary: true },
      ],
    };
  },
};

export const backend: Backend = isTauri ? tauriBackend : mockBackend;
