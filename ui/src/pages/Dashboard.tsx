import { Logo } from "../icons";
import { country, flag, type ExitLocation } from "../countries";
import { native } from "../components/Services";
import { useState, useEffect } from "react";
import { Traffic } from "../components/Traffic";
import { CopyButton, Notice, Spinner } from "../components/ui";
import { engineInfo, formatUptime } from "../format";
import { Icon } from "../icons";
import type { Translate } from "../i18n";
import type { Busy, ExitCheck, Settings, UiState } from "../types";

interface DashboardProps {
  t: Translate;
  data: UiState;
  busy: Busy;
  settingsPending: boolean;
  exit: ExitCheck | null;
  exitError: string | null;
  onMode: (mode: Settings["backend"]) => void;
  onStart: () => void;
  onStop: () => void;
  onTest: () => void;
  onBypass: () => void;
  onOpenSettings: () => void;
  onOpenLogs: () => void;
  onCopied: (ok: boolean) => void;
}

export function Dashboard({
  t,
  data,
  busy,
  settingsPending,
  exit,
  exitError,
  onMode,
  onStart,
  onStop,
  onTest,
  onBypass,
  onOpenSettings,
  onOpenLogs,
  onCopied,
}: DashboardProps) {
  const info = engineInfo(data);
  const automatic = data.settings.backend === "auto";
  const stopping = busy === "stop";
  const applying = busy === "save";
  const connected = info.ready && !stopping && !applying;
  const connecting =
    !connected && !stopping && !applying && (info.active || busy === "start");
  const readyForAction =
    !stopping && !applying && (info.active || connecting || !settingsPending);
  const active = connected || connecting;
  const state = connected ? "connected" : connecting ? "connecting" : "offline";
  const bridge = data.snapshot?.bridges;
  const aetherMode = data.snapshot?.aether_mode ?? data.settings.aether_mode;
  const engine = data.snapshot?.backend ?? data.settings.backend;
  const isAether = engine === "aether";
  const autoRoute = data.snapshot?.auto_route;
  const session = connected
    ? [data.snapshot?.pid, data.snapshot?.started_at, engine, autoRoute].join(
        "/",
      )
    : "";
  const [location, setLocation] = useState<ExitLocation | null>(null);
  useEffect(() => {
    setLocation(null);
    if (!session || data.demo) return;
    let cancelled = false;
    let timer = 0;
    async function refresh() {
      let delay = 300000;
      if (document.visibilityState === "hidden") delay = 15000;
      else
        try {
          const value = await native<ExitLocation>("exit_location");
          if (!cancelled) setLocation(value);
        } catch {
          if (!cancelled) setLocation(null);
          delay = 60000;
        }
      if (!cancelled) timer = window.setTimeout(refresh, delay);
    }
    void refresh();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [session, data.demo, exit]);

  const route =
    engine === "chain"
      ? (data.snapshot?.aether_mode || data.settings.chain.join(" → "))
          .split(" → ")
          .map((name) =>
            name === "proton"
              ? "Proton VPN"
              : name.charAt(0).toUpperCase() + name.slice(1),
          )
          .join(" → ")
      : engine === "xray"
        ? "Xray"
        : engine === "sing-box"
          ? "sing-box"
          : engine === "proton"
            ? "Proton VPN"
            : engine === "psiphon"
              ? "Psiphon"
              : autoRoute?.startsWith("aether-")
                ? "Aether · " + autoRoute.slice(7).toUpperCase()
                : isAether
                  ? t(
                      aetherMode === "aether-tor"
                        ? "engine.mode.aether-tor"
                        : aetherMode === "tor-aether"
                          ? "engine.mode.tor-aether"
                          : "engine.mode.aether",
                    )
                  : automatic && !info.ready
                    ? "Automatic"
                    : bridge?.active
                      ? `Tor via ${bridge.transports.join(", ") || "bridge"}`
                      : "Direct Tor";
  const host = data.snapshot?.socks ?? data.settings.socks_listen;
  const status = applying
    ? "Applying settings"
    : stopping
      ? "Disconnecting"
      : connected
        ? "Connected"
        : connecting
          ? "Connecting"
          : "Disconnected";
  const [details, setDetails] = useState(false);
  const action = applying
    ? "Applying…"
    : stopping
      ? "Disconnecting…"
      : connecting
        ? "Cancel"
        : connected
          ? "Disconnect"
          : "Connect";
  const toggle = active ? onStop : onStart;
  const mode =
    data.mobile || data.settings.tun_enabled ? "System VPN" : "Local proxy";
  return (
    <div className="connection" data-state={state}>
      <header className="bar">
        <button aria-label="Settings" onClick={onOpenSettings}>
          <Icon name="menu" size={24} />
        </button>
        <span className="brand"><Logo size={27} />Duru VPN</span>
        <button
          className="toggle"
          aria-label={action}
          disabled={!readyForAction}
          onClick={toggle}
        >
          <span>
            {connecting || stopping || applying ? (
              <Spinner size={16} />
            ) : (
              <Icon name={connected ? "shield" : "chevronRight"} size={17} />
            )}
          </span>
        </button>
      </header>
      <button className="ribbon" onClick={toggle} disabled={!readyForAction}>
        <strong aria-live="polite">{status}</strong>
        <span>
          {connected
            ? (location ? flag(location.country) + " " : "") +
              route +
              " · " +
              formatUptime(t, data.snapshot?.started_at)
            : connecting
              ? (info.blocked
                  ? "Taking longer than usual"
                  : automatic
                    ? "Testing routes"
                    : route) + " · Cancel"
              : settingsPending
                ? "Applying settings…"
                : "Tap to connect"}
        </span>
      </button>
      {data.error && (
        <Notice title="Connection needs attention">{data.error}</Notice>
      )}
      <Traffic
        data={data}
        connected={connected}
        location={location}
        exit={exit}
        onTest={onTest}
        onBypass={onBypass}
        busy={busy}
        route={route}
      />
      {exitError && (
        <p className="field-error" role="alert">
          {exitError}
        </p>
      )}
      <h2>Connection</h2>
      <button className="line" onClick={onOpenSettings}>
        <i>
          <Icon name="route" size={20} />
        </i>
        <div>
          <strong>{automatic ? "Automatic" : route}</strong>
          <small>{mode} · Connection Mode</small>
        </div>
        <Icon name="chevronRight" size={17} />
      </button>
      {!automatic && (
        <button
          className="line link"
          disabled={applying}
          onClick={() => onMode("auto")}
        >
          Use Auto
        </button>
      )}
      <button
        className="line"
        onClick={() => setDetails(!details)}
        aria-expanded={details}
      >
        <i>
          <Icon name="shield" size={19} />
        </i>
        Connection details
        <span>
          {connected && location
            ? country(location.country)
            : connected && exit
              ? exit.ip
              : mode}
        </span>
        <Icon name={details ? "chevronDown" : "chevronRight"} size={17} />
      </button>
      {connected && location && (
        <div className="line exit-ip">
          <div>
            <strong>Exit IP</strong>
            <small>{country(location.country)} · Cloudflare</small>
          </div>
          <span>{location.ip}</span>
          <CopyButton
            value={location.ip}
            label="Copy exit IP"
            onResult={onCopied}
          />
        </div>
      )}
      {details && (
        <div className="line">
          SOCKS5<span>{host}</span>
          <CopyButton
            value={host}
            label="Copy proxy address"
            onResult={onCopied}
          />
        </div>
      )}
      <button className="line" onClick={onOpenLogs}>
        <i>
          <Icon name="terminal" size={18} />
        </i>
        View Logs
        <span />
        <Icon name="chevronRight" size={17} />
      </button>
      <footer>
        {data.demo ? "Browser preview" : "Duru VPN " + data.version} · {mode}
      </footer>
    </div>
  );
}
