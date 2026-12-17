import { Badge, CopyButton, Notice, Spinner } from "../components/ui";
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
  onOpenSettings: () => void;
  onOpenLogs: () => void;
  onCopied: (ok: boolean) => void;
}

export function Dashboard({
  t, data, busy, settingsPending, exit, exitError, onMode, onStart, onStop,
  onTest, onOpenSettings, onOpenLogs, onCopied,
}: DashboardProps) {
  const info = engineInfo(data);
  const automatic = data.settings.backend === "auto";
  const stopping = busy === "stop";
  const applying = busy === "save";
  const connected = info.ready && !stopping && !applying;
  const connecting = !connected && !stopping && !applying && (info.active || busy === "start");
  const readyForAction = !stopping && !applying && (info.active || connecting || !settingsPending);
  const active = connected || connecting;
  const state = connected ? "connected" : connecting ? "connecting" : "offline";
  const bridge = data.snapshot?.bridges;
  const aetherMode = data.snapshot?.aether_mode ?? data.settings.aether_mode;
  const engine = data.snapshot?.backend ?? data.settings.backend;
  const isAether = engine === "aether";
  const route = engine === "psiphon" ? "Psiphon" : isAether
    ? t(aetherMode === "aether-tor" ? "engine.mode.aether-tor"
      : aetherMode === "tor-aether" ? "engine.mode.tor-aether" : "engine.mode.aether")
    : bridge?.active ? `Tor via ${bridge.transports.join(", ") || "bridge"}` : "Direct Tor";
  const host = data.snapshot?.socks ?? data.settings.socks_listen;
  const status = applying ? "Applying settings" : stopping ? "Disconnecting"
    : connected ? "Connected" : connecting ? "Connecting" : "Disconnected";
  const proxyDescription = data.snapshot?.tun?.active
    ? "System tunnel is active"
    : data.mobile ? "Android VPN is inactive" : "Only apps using the local proxy are routed";

  return (
    <div className="connection">
      <section className="connection-hero" data-state={state} aria-label="Connection">
        <div className="connection-hero-top">
          <Badge tone={connected ? "good" : connecting ? "warn" : "neutral"}>
            <span className="connection-dot" />
            <span>{data.mobile || (data.snapshot?.tun?.enabled ?? data.settings.tun_enabled) ? "System VPN" : "Local proxy"}</span>
          </Badge>
        </div>

        <div className="connection-control">
          <div className="connection-power" aria-hidden="true">
            {stopping || applying ? <Spinner size={34} /> : <Icon name="power" size={37} />}
          </div>
          <h1 aria-live="polite" aria-atomic="true">{connected ? "You're connected" : status}</h1>
          <p>
            {applying ? "Updating the connection with your new settings."
              : stopping ? "Closing the connection."
              : connected ? proxyDescription
              : connecting ? info.blocked ? "Connection is taking longer than usual."
                : automatic ? "Testing routes for a working Tor connection." : "Preparing the selected route."
              : settingsPending ? "Finish editing settings before connecting."
              : "Connect to start routing traffic."}
          </p>
          {connecting && !automatic && info.fraction > 0 && (
            <progress aria-label="Connection progress" value={info.fraction} max={1} />
          )}
          <button type="button" className="btn connection-action" disabled={!readyForAction}
            onClick={active ? onStop : onStart}>
            {applying ? "Applying…" : stopping ? "Disconnecting…" : connecting ? "Cancel" : connected ? "Disconnect" : "Connect"}
          </button>
        </div>
      </section>

      {data.error && <Notice title="Connection needs attention">{data.error}</Notice>}
      <section className="connection-card" aria-label="Connection route">
        <div className="connection-row">
          <span className="connection-row-icon"><Icon name="route" size={19} /></span>
          <div className="connection-row-main">
            <h2>Connection mode</h2>
            <p>{automatic ? "Automatic Tor route selection" : isAether ? "Aether" : engine === "psiphon" ? "Psiphon" : "Manual Tor"}</p>
          </div>
          <button type="button" className="btn btn-quiet connection-route-button" onClick={onOpenSettings}>
            Settings <Icon name="chevronRight" size={14} />
          </button>
        </div>
        {!automatic && (
          <button type="button" className="connection-auto-button" onClick={() => onMode("auto")} disabled={applying}>
            <Icon name="zap" size={15} /> Use Auto
          </button>
        )}
      </section>

      <section className="connection-card" aria-label="Connection details">
        <div className="connection-row">
          <span className="connection-row-icon"><Icon name="activity" size={19} /></span>
          <div className="connection-row-main">
            <h2>{connected ? route : "Connection details"}</h2>
            <p>{connected ? `Uptime ${formatUptime(t, data.snapshot?.started_at)}` : "Waiting for a connection"}</p>
          </div>
          <button type="button" className="btn btn-quiet connection-route-button" onClick={onOpenLogs}>
            Logs <Icon name="chevronRight" size={14} />
          </button>
        </div>
        <dl className="connection-details">
          {!data.mobile && (
            <div>
              <dt>SOCKS5 proxy</dt>
              <dd><code>{host}</code><CopyButton value={host} label="Copy proxy address" onResult={onCopied} /></dd>
            </div>
          )}
          <div>
            <dt>Exit IP</dt>
            <dd>
              {connected && exit && <code>{exit.ip}</code>}
              {(!exit || !connected) && <span>—</span>}
              <button type="button" className="btn btn-quiet" onClick={onTest}
                disabled={!connected || busy !== null}>
                {busy === "test" ? "Checking…" : "Check"}
              </button>
            </dd>
          </div>
          {connected && exit && <div><dt>Exit check latency</dt><dd>{exit.latency_ms} ms</dd></div>}
        </dl>
        {exitError && <p className="connection-error" role="status">{exitError}</p>}
      </section>
    </div>
  );
}
