import { country, flag, type ExitLocation } from "../countries";
import { native } from "../components/Services";
import { useState, useEffect, useRef } from "react";
import { Traffic } from "../components/Traffic";
import { CopyButton, Notice, Spinner } from "../components/ui";
import { engineInfo, formatUptime } from "../format";
import { backend, pauseResumeAt } from "../bridge";
import { formatPauseCountdown, PAUSE_DIRECT_WARNING } from "../platform";
import { Icon } from "../icons";
import type { Translate } from "../i18n";
import type { Busy, ExitCheck, Settings, UiState } from "../types";

interface DashboardProps {
  visible: boolean;
  rotate: boolean;
  t: Translate;
  data: UiState;
  busy: Busy;
  settingsPending: boolean;
  exit: ExitCheck | null;
  exitError: string | null;
  onMode: (mode: Settings["backend"]) => void;
  onStart: () => void;
  onStop: () => void;
  onPause: (action: "pause" | "resume") => void;
  onReconnect: () => void;
  onNewConnection: () => void;
  onTest: () => void;
  onBypass: () => void;
  onOpenSettings: () => void;
  onOpenLogs: () => void;
  onCopied: (ok: boolean) => void;
}

export function Dashboard({
  visible,
  rotate,
  t,
  data,
  busy,
  settingsPending,
  exit,
  exitError,
  onMode,
  onStart,
  onStop,
  onPause,
  onReconnect,
  onNewConnection,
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
  const manual = !!data.trafficPaused && !stopping;
  const paused = manual || (connecting && data.snapshot?.state === "paused");
  // Desktop Pause is direct and unprotected; Android keeps its own
  // pause semantics, so the warning and timed pause are desktop-only.
  const desktop = !data.mobile;
  const [pauseError, setPauseError] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const resumeAt = manual && desktop ? pauseResumeAt() : null;
  const countdown = formatPauseCountdown(resumeAt, nowMs);
  useEffect(() => {
    if (!resumeAt) return;
    setNowMs(Date.now());
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [resumeAt]);
  const pause5 = () => {
    setPauseError(null);
    void backend.pauseVpn5Min().catch((error: unknown) => {
      setPauseError(
        error instanceof Error ? error.message : "Could not pause for 5 minutes",
      );
    });
  };
  const options = connected || manual;
  const actions = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (!options) actions.current?.close();
  }, [options]);
  const state = paused ? "paused" : connected ? "connected" : connecting ? "connecting" : "offline";
  const bridge = data.snapshot?.bridges;
  const aetherMode = data.snapshot?.aether_mode ?? data.settings.aether_mode;
  const engine = data.snapshot?.backend ?? data.settings.backend;
  const isAether = engine === "aether";
  const autoRoute = data.snapshot?.auto_route;
  const session = connected && !manual
    ? [data.snapshot?.pid, data.snapshot?.started_at, engine, autoRoute].join(
        "/",
      )
    : "";
  const [trace, setTrace] = useState<{ session: string; value: ExitLocation } | null>(null);
  const location = trace?.session === session ? trace.value : null;
  const [latencyOpen, setLatencyOpen] = useState(false);
  const [traceFailed, setTraceFailed] = useState(false);
  const lastTrace = useRef(0);
  const measuring = visible && latencyOpen;
  useEffect(() => {
    lastTrace.current = 0;
    setTrace(null);
    setTraceFailed(false);
  }, [session]);

  // Share one Cloudflare trace between the header and the latency graph.
  // Manual exit checks use another origin and stay out of this series.
  useEffect(() => {
    if (!session || data.demo || !visible) return;
    let cancelled = false;
    let timer = 0;
    let reading = false;
    const interval = measuring ? 6000 : 300000;
    async function refresh() {
      if (cancelled || reading || document.hidden) return;
      window.clearTimeout(timer);
      const left = lastTrace.current + interval - performance.now();
      if (lastTrace.current && left > 0) {
        timer = window.setTimeout(refresh, left);
        return;
      }
      reading = true;
      try {
        const value = await native<ExitLocation>("exit_location");
        if (!cancelled) {
          lastTrace.current = performance.now();
          setTrace({ session, value });
          setTraceFailed(false);
        }
      } catch {
        if (!cancelled) {
          setTraceFailed(true);
          setTrace(null);
        }
      } finally {
        reading = false;
        if (!cancelled) timer = window.setTimeout(refresh, Math.min(interval, 60000));
      }
    }
    void refresh();
    document.addEventListener("visibilitychange", refresh);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [session, data.demo, measuring, visible]);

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
      : engine === "lantern" ? "Lantern · Beta"
      : engine === "subscription" ? "Subscriptions"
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
  const status = manual && desktop
    ? "Paused — direct, unprotected"
    : paused ? "Paused" : applying
    ? "Applying settings"
    : stopping
      ? "Disconnecting"
      : connected
        ? "Connected"
        : connecting
          ? "Connecting"
          : "Disconnected";
  const [details, setDetails] = useState(false);
  const action = manual ? "Resume or disconnect" : applying
    ? "Applying…"
    : stopping
      ? "Disconnecting…"
      : connecting
        ? "Cancel"
        : connected
          ? "Connection options"
          : "Connect";
  const toggle = options ? () => actions.current?.showModal() : active ? onStop : onStart;
  const choose = (action: () => void) => {
    actions.current?.close();
    action();
  };
  const mode =
    data.mobile || data.settings.tun_enabled ? "System VPN" : "Local proxy";
  return (
    <div className="connection" data-state={state}>
      <dialog ref={actions} className="connection-options" aria-labelledby="connection-options-title"
        onClick={(event) => { if (event.target === event.currentTarget) actions.current?.close(); }}>
        <div>
          <header><strong id="connection-options-title">Connection options</strong>
            <button aria-label="Close" onClick={() => actions.current?.close()}>×</button>
          </header>
          <button disabled={!!busy || settingsPending} onClick={() => choose(() => onPause(manual ? "resume" : "pause"))}>
            <Icon name={manual ? "play" : "pause"} size={20} />
            <span>{manual ? "Resume" : "Pause"}<small>{manual
              ? countdown
                ? `Direct and unprotected now · auto-resumes in ${countdown} · tap to resume now`
                : desktop
                  ? "Direct and unprotected now · send traffic through the VPN again"
                  : "Send traffic through the VPN again"
              : desktop
                ? "Go direct and unprotected, engine stays ready to resume"
                : "Pause the VPN and keep the engine ready to resume"}</small></span>
          </button>
          {!manual && desktop && (
            <button disabled={!!busy || settingsPending} onClick={() => choose(pause5)}>
              <Icon name="pause" size={20} />
              <span>Pause 5 min<small>Direct and unprotected for 5 minutes, then resume automatically</small></span>
            </button>
          )}
          {manual && desktop && !countdown && (
            <button disabled={!!busy || settingsPending} onClick={() => choose(pause5)}>
              <Icon name="pause" size={20} />
              <span>Resume in 5 min<small>Stay direct and unprotected, then resume automatically</small></span>
            </button>
          )}
          {manual && desktop && countdown && (
            <button disabled={!!busy || settingsPending} onClick={() => choose(() => onPause("pause"))}>
              <Icon name="pause" size={20} />
              <span>Stay paused<small>Cancel auto-resume and stay direct and unprotected</small></span>
            </button>
          )}
          {!manual && <button disabled={!!busy || settingsPending} onClick={() => choose(onReconnect)}>
            <Icon name="refresh" size={20} /><span>Reconnect<small>Restart with your current settings</small></span>
          </button>}
          <button className="end-session" onClick={() => choose(onStop)}>
            <Icon name="power" size={20} /><span>Disconnect<small>Stop the current session</small></span>
          </button>
          {!manual && <button disabled={!!busy || settingsPending} onClick={() => choose(onNewConnection)}>
            <Icon name="route" size={20} /><span>New connection<small>Choose another route or server</small></span>
          </button>}
        </div>
      </dialog>
      <header className="bar">
        <button aria-label="Settings" onClick={onOpenSettings}>
          <Icon name="menu" size={24} />
        </button>
        <span className="brand">Duru VPN</span>
        <button
          className="toggle"
          aria-label={action}
          aria-haspopup={options ? "dialog" : undefined}
          disabled={!readyForAction}
          onClick={toggle}
        >
          <span>
            {(connecting && !paused) || stopping || applying ? (
              <Spinner size={16} />
            ) : (
              <Icon name={manual ? "play" : connected ? "shield" : "chevronRight"} size={17} />
            )}
          </span>
        </button>
      </header>
      <button className="ribbon" onClick={toggle} disabled={!readyForAction}>
        <strong aria-live="polite">{status}</strong>
        <span>
          {manual
            ? desktop
              ? countdown
                ? `Direct and unprotected · resumes in ${countdown} · tap to resume or disconnect`
                : "Direct and unprotected · tap to resume or disconnect"
              : "Paused · Tap to resume or disconnect"
            : connected
            ? (location ? flag(location.country) + " " : "") +
              route +
              " · " +
              formatUptime(t, data.snapshot?.started_at)
            : paused ? "Waiting for internet · Cancel" : connecting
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
      {manual && desktop && (
        <Notice title="Paused — direct internet">
          {PAUSE_DIRECT_WARNING}
          {countdown
            ? ` The VPN resumes automatically in ${countdown}; Resume or Disconnect cancels that.`
            : " Resume when you want protection again."}
          {" "}Open connections were closed so apps reconnect directly.
        </Notice>
      )}
      {pauseError && (
        <Notice title="Pause needs attention">{pauseError}</Notice>
      )}
      {data.error && (
        <Notice title="Connection needs attention">{data.error}</Notice>
      )}
      <Traffic
        rotate={rotate && visible}
        onLatencyOpen={setLatencyOpen}
        traceFailed={traceFailed}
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
