import { flag, flagImage, place, type ExitLocation } from "../countries";
import { native } from "../components/Services";
import { useState, useEffect, useRef } from "react";
import { Traffic } from "../components/Traffic";
import { CopyButton, Notice, Spinner } from "../components/ui";
import { engineInfo } from "../format";
import { connectDetail, isDetailedPhase } from "../tunstatus";
import { pauseResumeAt } from "../bridge";
import { formatPauseCountdown } from "../platform";
import { connectedSeconds, formatConnectedTime, dnsProviderLabel, pauseKind, routeHealthNote } from "../uiux";
import { Icon } from "../icons";
import { tr, type Translate } from "../i18n";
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
  onPause: (action: "pause" | "pause5" | "resume") => Promise<boolean>;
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
  // Pause is direct and unprotected on Android, Windows and Linux
  // alike; only Android lockdown stays fail-closed. The warning and
  // the timed pause therefore show on every platform.
  const kind = pauseKind({
    mobile: data.mobile,
    lockdown: data.lockdown,
    direct: data.direct,
  });
  const blocked = kind === "blocked";
  const [nowMs, setNowMs] = useState(() => Date.now());
  const resumeAt = manual ? pauseResumeAt() : null;
  const countdown = formatPauseCountdown(resumeAt, nowMs);
  useEffect(() => {
    // Tick while connected for uptime, and while paused for the countdown.
    // Without connected here the only timer was the pause countdown, so
    // uptime used the stale mount-time nowMs and stayed stuck at 0s.
    if (!connected && !resumeAt && !manual) return;
    setNowMs(Date.now());
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [connected, resumeAt, manual]);
  // Optimistic pause/resume: the moment the user taps, traffic is
  // already going direct (or blocked), so the UI must stop saying
  // "Connected" immediately instead of waiting for the next poll.
  const [transition, setTransition] = useState<"pausing" | "resuming" | null>(null);
  useEffect(() => {
    if (transition === "pausing" && manual) setTransition(null);
    if (transition === "resuming" && !manual) setTransition(null);
    if (!transition) return;
    const timer = window.setTimeout(() => setTransition(null), 15000);
    return () => window.clearTimeout(timer);
  }, [transition, manual]);
  // Startup phase + locally ticking elapsed seconds, so a slow TUN
  // install shows where it is (installing tunnel/routes, verifying…)
  // instead of one opaque "Connecting". Elapsed is local: it starts
  // when this view first sees the connecting state.
  const phase = data.snapshot?.phase ?? (busy === "start" ? "starting" : null);
  // Candidate/stage detail (auto_route names candidates still trying), so
  // a long TUN stage updates instead of staying static. Generic engine
  // startup keeps the old "Connecting"/"Testing routes" wording; only
  // phases that genuinely differ from that get their own label.
  const phaseDetail = connectDetail(data.snapshot);
  const detailed = isDetailedPhase(phase);
  const phaseLabel = !detailed
    ? null
    : phase === "installing_tun"
      ? t("phase.installing_tun")
      : phase === "socks_ready"
        ? t("phase.socks_ready")
        : phase === "installing_routes"
          ? t("phase.installing_routes")
          : phase === "verifying"
            ? t("phase.verifying")
            : phase === "waiting_network"
              ? t("phase.waiting_network")
              : phase === "retrying"
                ? t("phase.retrying")
                : null;
  const connectStarted = useRef<number | null>(null);
  const [connectElapsed, setConnectElapsed] = useState(0);
  useEffect(() => {
    if (!connecting || paused) {
      connectStarted.current = null;
      setConnectElapsed(0);
      return;
    }
    if (connectStarted.current == null) connectStarted.current = Date.now();
    const tick = () =>
      setConnectElapsed(
        Math.max(0, Math.floor((Date.now() - (connectStarted.current ?? Date.now())) / 1000)),
      );
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => window.clearInterval(timer);
  }, [connecting, paused]);
  const runPause = (action: "pause" | "pause5" | "resume") => {
    setTransition(action === "resume" ? "resuming" : "pausing");
    void onPause(action).then((ok) => {
      if (!ok) setTransition(null);
    });
  };
  const pause5 = () => runPause("pause5");
  // Uptime excludes paused time: after Resume it must not claim the
  // direct/blocked pause was protected connection time.
  const pausedTotal = useRef(0);
  const pauseStarted = useRef<number | null>(null);
  const sessionKey = data.snapshot?.started_at ?? null;
  const lastSession = useRef<number | null>(null);
  if (lastSession.current !== sessionKey) {
    lastSession.current = sessionKey;
    pausedTotal.current = 0;
    pauseStarted.current = null;
  }
  useEffect(() => {
    if (manual && pauseStarted.current == null) {
      pauseStarted.current = Date.now();
    } else if (!manual && pauseStarted.current != null) {
      pausedTotal.current += Date.now() - pauseStarted.current;
      pauseStarted.current = null;
    }
  }, [manual]);
  const uptime = formatConnectedTime(
    connectedSeconds({
      startedAt: sessionKey,
      pausedMs:
        pausedTotal.current +
        (manual && pauseStarted.current != null
          ? nowMs - pauseStarted.current
          : 0),
      nowMs,
    }),
    {
      na: t("uptime.na"),
      hm: t("uptime.hm"),
      ms: t("uptime.ms"),
      s: t("uptime.s"),
    },
  );
  const [onboarded, setOnboarded] = useState(() => {
    try {
      return localStorage.getItem("duru-vpn.onboarded") === "1";
    } catch {
      return true;
    }
  });
  const dismissOnboarding = () => {
    setOnboarded(true);
    try {
      localStorage.setItem("duru-vpn.onboarded", "1");
    } catch {
      /* Dismissal still applies for this session. */
    }
  };
  const options = connected || manual;
  const actions = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (!options) actions.current?.close();
  }, [options]);
  const state = transition === "pausing" || paused ? "paused" : connected ? "connected" : connecting ? "connecting" : "offline";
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
    engine === "dns-tunnel"
      ? dnsProviderLabel(autoRoute ?? data.settings.dns_provider)
      : engine === "chain"
      ? (data.snapshot?.aether_mode || data.settings.chain.join(" → "))
          .split(" → ")
          .map((name) =>
            name === "proton"
              ? "Proton VPN"
              : name.charAt(0).toUpperCase() + name.slice(1),
          )
          .join(" → ")
      : engine === "lantern" ? tr("Lantern · Beta")
      : engine === "subscription" ? tr("Subscriptions")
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
                    ? tr("Automatic")
                    : bridge?.active
                      ? tr("Tor via {transports}", { transports: bridge.transports.join(", ") || tr("bridge") })
                      : tr("Direct Tor");
  const host = data.snapshot?.socks ?? data.settings.socks_listen;
  const status =
    transition === "pausing"
      ? t("status.pausing")
      : transition === "resuming"
        ? t("status.resuming")
        : manual
          ? t(blocked ? "status.pausedBlocked" : "status.pausedDirect")
          : paused
            ? t(blocked ? "status.pausedBlocked" : "status.pausedDirect")
            : applying
              ? t("status.applying")
              : stopping
                ? t("status.disconnecting")
                : connected
                  ? t("status.connected")
                  : connecting
                    ? t("status.connecting")
                    : t("status.disconnected");
  const [details, setDetails] = useState(false);
  const action = manual ? t("status.tapResume") : applying
    ? t("status.applying")
    : stopping
      ? t("status.disconnecting")
      : connecting
        ? t("action.cancel")
        : connected
          ? t("pause.options")
          : t("action.connect");
  const toggle = options ? () => actions.current?.showModal() : active ? onStop : onStart;
  const choose = (action: () => void) => {
    actions.current?.close();
    action();
  };
  const mode =
    data.mobile || data.settings.tun_enabled ? "System VPN" : "Local proxy";
  const ribbonFlag = connected && location ? flagImage(location.country) : null;
  const routeHealth = connected ? data.snapshot?.route_health?.state : undefined;
  const healthNote = routeHealthNote(routeHealth, {
    degraded: tr("Slow route"),
    switching: tr("Switching route"),
  });
  return (
    <div
      className="connection"
      data-state={state}
      data-health={routeHealth !== "healthy" && routeHealth ? routeHealth : undefined}
    >
      <dialog ref={actions} className="connection-options" aria-labelledby="connection-options-title"
        onClick={(event) => { if (event.target === event.currentTarget) actions.current?.close(); }}>
        <div>
          <header><strong id="connection-options-title">{t("pause.options")}</strong>
            <button aria-label={t("action.close")} onClick={() => actions.current?.close()}>×</button>
          </header>
          <button disabled={!!busy || settingsPending} onClick={() => choose(() => runPause(manual ? "resume" : "pause"))}>
            <Icon name={manual ? "play" : "pause"} size={20} />
            <span>{manual ? t("pause.resume") : t("pause.pause")}<small>{manual
              ? countdown
                ? t("pause.resumeIn", { time: countdown })
                : t(blocked ? "pause.resumeBlocked" : "pause.resumeDirect")
              : t(blocked ? "pause.goBlocked" : "pause.goDirect")}</small></span>
          </button>
          {!manual && (
            <button disabled={!!busy || settingsPending} onClick={() => choose(pause5)}>
              <Icon name="pause" size={20} />
              <span>{t("pause.five")}<small>{t(blocked ? "pause.fiveBlocked" : "pause.fiveDirect")}</small></span>
            </button>
          )}
          {manual && !countdown && (
            <button disabled={!!busy || settingsPending} onClick={() => choose(pause5)}>
              <Icon name="pause" size={20} />
              <span>{t("pause.resumeInFive")}<small>{t(blocked ? "pause.stayBlocked" : "pause.stayDirect")}</small></span>
            </button>
          )}
          {manual && countdown && (
            <button disabled={!!busy || settingsPending} onClick={() => choose(() => runPause("pause"))}>
              <Icon name="pause" size={20} />
              <span>{t("pause.stayPaused")}<small>{t(blocked ? "pause.cancelAutoBlocked" : "pause.cancelAutoDirect")}</small></span>
            </button>
          )}
          {!manual && <button disabled={!!busy || settingsPending} onClick={() => choose(onReconnect)}>
            <Icon name="refresh" size={20} /><span>{tr("Reconnect")}<small>{tr("Restart with your current settings")}</small></span>
          </button>}
          <button className="end-session" onClick={() => choose(onStop)}>
            <Icon name="power" size={20} /><span>{t("action.disconnect")}<small>{tr("Stop the current session")}</small></span>
          </button>
          {!manual && <button disabled={!!busy || settingsPending} onClick={() => choose(onNewConnection)}>
            <Icon name="route" size={20} /><span>{tr("New connection")}<small>{tr("Choose another route or server")}</small></span>
          </button>}
        </div>
      </dialog>
      <header className="bar">
        <button aria-label={tr("Settings")} onClick={onOpenSettings}>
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
            {transition || (connecting && !paused) || stopping || applying ? (
              <Spinner size={16} />
            ) : (
              <Icon name={manual ? "play" : connected ? "shield" : "power"} size={17} />
            )}
          </span>
        </button>
      </header>
      <button className="ribbon" onClick={toggle} disabled={!readyForAction}>
        {ribbonFlag && (
          <i
            className="ribbon-flag"
            aria-hidden="true"
            style={{ backgroundImage: `url("${ribbonFlag}")` }}
          />
        )}
        <strong aria-live="polite">{status}</strong>
        <span>
          {transition === "pausing"
            ? t(blocked ? "status.pausingBlocked" : "status.pausingDirect")
            : transition === "resuming"
              ? t("status.resuming")
              : manual
                ? countdown
                  ? t(blocked ? "status.blockedResumes" : "status.directResumes", { time: countdown })
                  : t(blocked ? "status.blockedTap" : "status.directTap")
                : connected
                  ? (location ? flag(location.country) + " " : "") +
                    route +
                    " · " +
                    uptime +
                    (healthNote ? " · " + healthNote : "")
                  : paused ? tr("Waiting for internet · Cancel") : connecting
                    ? info.blocked
                      ? tr("Taking longer than usual · Cancel")
                      : phaseLabel
                        ? phaseLabel +
                          (phaseDetail ? " · " + phaseDetail : "") +
                          " · " +
                          t("phase.elapsed", { seconds: connectElapsed }) +
                          " · " +
                          tr("Cancel")
                        : automatic
                          ? tr("Testing routes · Cancel")
                          : tr("{route} · Cancel", { route })
                    : settingsPending
                      ? t("settings.applying")
                      : t("status.tapConnect")}
        </span>
      </button>
      {manual && (
        <Notice title={t(blocked ? "pause.noticeBlocked" : "pause.noticeDirect")}>
          {t(blocked ? "pause.warningBlocked" : "pause.warningDirect")}
          {countdown
            ? " " + t("pause.autoResume", { time: countdown })
            : " " + t("pause.resumeWhen")}
          {!blocked && " " + t("pause.connectionsClosed")}
        </Notice>
      )}
      {!onboarded && (
        <section className="onboarding" aria-label={t("onboard.title")}>
          <strong>{t("onboard.title")}</strong>
          <p>{t("onboard.auto")}</p>
          <p>{data.mobile
            ? t("onboard.systemVpn")
            : data.settings.tun_enabled
              ? t("onboard.systemTunnel")
              : t("onboard.localProxy")}</p>
          {!data.mobile && !data.settings.tun_enabled && (
            <p>{t("onboard.systemTunnel")}</p>
          )}
          <div className="onboarding-actions">
            <button className="btn btn-primary" onClick={dismissOnboarding}>
              {t("onboard.gotIt")}
            </button>
            <button className="btn btn-quiet" onClick={() => { dismissOnboarding(); onOpenSettings(); }}>
              {t("onboard.openMode")}
            </button>
          </div>
        </section>
      )}
      {data.error && (
        <Notice title={tr("Connection needs attention")}>{data.error}</Notice>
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
      <h2>{tr("Connection")}</h2>
      <button className="line" onClick={onOpenSettings}>
        <i>
          <Icon name="route" size={20} />
        </i>
        <div>
          <strong>{automatic ? tr("Automatic") : route}</strong>
          <small>{tr("{mode} · Connection Mode", { mode: mode === "Local proxy" ? tr("Local proxy") : tr("System VPN") })}</small>
          <small>{t(mode === "Local proxy" ? "coverage.localProxy" : "coverage.system")}</small>
        </div>
        <Icon name="chevronRight" size={17} />
      </button>
      {!automatic && (
        <button
          className="line link"
          disabled={applying}
          onClick={() => onMode("auto")}
        >
          {tr("Use Auto")}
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
        {tr("Connection details")}
        <span>
          {connected && location
            ? place(location)
            : connected && exit
              ? exit.ip
              : mode === "Local proxy" ? tr("Local proxy") : tr("System VPN")}
        </span>
        <Icon name={details ? "chevronDown" : "chevronRight"} size={17} />
      </button>
      {connected && location && (
        <div className="line exit-ip">
          <div>
            <strong>{tr("Exit IP")}</strong>
            <small>{place(location)}</small>
          </div>
          <span>{location.ip}</span>
          <CopyButton
            value={location.ip}
            label={tr("Copy exit IP")}
            onResult={onCopied}
          />
        </div>
      )}
      {details && (
        <div className="line">
          SOCKS5<span>{host}</span>
          <CopyButton
            value={host}
            label={tr("Copy proxy address")}
            onResult={onCopied}
          />
        </div>
      )}
      <button className="line" onClick={onOpenLogs}>
        <i>
          <Icon name="terminal" size={18} />
        </i>
        {tr("View Logs")}
        <span />
        <Icon name="chevronRight" size={17} />
      </button>
      <footer>
        {data.demo ? tr("Browser preview") : "Duru VPN " + data.version} · {mode === "Local proxy" ? tr("Local proxy") : tr("System VPN")}
      </footer>
    </div>
  );
}
