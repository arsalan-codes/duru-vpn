import { engineInfo, formatUptime, stateLabel } from "../format";
import { Icon } from "../icons";
import type { Key, Translate } from "../i18n";
import type { Busy, ExitCheck, UiState } from "../types";
import { LogLines } from "../components/LogView";
import { Badge, CopyButton, Notice, PowerOrb, Spinner } from "../components/ui";

export function Dashboard({
  t,
  data,
  busy,
  exit,
  exitError,
  onStart,
  onStop,
  onTest,
  onOpenSettings,
  onOpenLogs,
  onCopied,
}: {
  t: Translate;
  data: UiState;
  busy: Busy;
  exit: ExitCheck | null;
  exitError: string | null;
  onStart: () => void;
  onStop: () => void;
  onTest: () => void;
  onOpenSettings: () => void;
  onOpenLogs: () => void;
  onCopied: (ok: boolean) => void;
}) {
  const info = engineInfo(data);
  const snapshot = data.snapshot;
  const settings = data.settings;
  const uptime = formatUptime(t, snapshot?.started_at);
  const address = snapshot?.socks ?? settings.socks_listen;
  const mode = snapshot?.mode ?? settings.connect_mode;
  const backend = snapshot?.backend || settings.backend;
  const aetherMode = snapshot?.aether_mode || settings.aether_mode;
  const engineLabel =
    backend === "aether"
      ? t(
          aetherMode === "aether-tor"
            ? "engine.mode.aether-tor"
            : aetherMode === "tor-aether"
              ? "engine.mode.tor-aether"
              : "engine.mode.aether",
        )
      : t(`mode.${mode}`);
  const lanes = snapshot?.lanes ?? settings.lanes;
  const pct = Math.round(info.fraction * 100);
  const starting = info.state === "starting" || info.state === "blocked";
  const busyToggle = busy === "start" || busy === "stop";
  // Disconnect must stay available while startup is still in progress.
  const canStop = info.active && busy !== "stop" && busy !== "save";
  const orbDisabled = info.active
    ? !canStop
    : busy !== null || !data.binary_path;
  const activeTun = Boolean(snapshot?.tun?.active);
  const tunLabel = activeTun
    ? `${snapshot?.tun?.name} · ${
        snapshot?.tun?.kill_switch ? t("tun.killOn") : t("tun.killOff")
      }`
    : t("tun.off");
  const endsInTor = !(
    backend === "aether" && aetherMode !== "aether-tor"
  );
  const exitTone = exit?.is_tor || !endsInTor ? "good" : "bad";
  const exitBadgeLabel = exit?.is_tor
    ? t("exit.tor")
    : endsInTor
      ? t("exit.notTor")
      : t("exit.warp");
  const exitNote = exit?.is_tor
    ? t("exit.viaTor")
    : endsInTor
      ? t("exit.viaNotTor")
      : t("exit.viaWarp");
  const bridgesActive = Boolean(snapshot?.bridges?.active);
  const bridgesSummary = snapshot?.bridges;
  const bridgesLabel = bridgesActive
    ? t("bridges.activeSummary", {
        mode:
          bridgesSummary?.mode === "manual"
            ? t("bridges.manual")
            : t("bridges.auto"),
        count: bridgesSummary?.count ?? 0,
      })
    : t("bridges.off");

  return (
    <div className="dashboard">
      <section className="card hero" data-state={info.state}>
        <div className="hero-glow" aria-hidden="true" />
        <div className="hero-body">
          <PowerOrb
            state={info.state}
            fraction={info.fraction}
            busy={busyToggle}
            disabled={orbDisabled}
            onClick={info.active ? onStop : onStart}
            title={info.active ? t("action.stop") : t("action.start")}
          />
          <div className="hero-copy">
            <div className="eyebrow">
              <span className="eyebrow-dot" />
              <span>{stateLabel(t, info.state)}</span>
              {starting && <span className="eyebrow-pct">{pct}%</span>}
            </div>
            <h1 className="hero-title">
              {t(`hero.${info.state}.title` as Key)}
            </h1>
            <p className="hero-sub">{t(`state.${info.state}.sub` as Key)}</p>
            {info.state === "blocked" && snapshot?.blocked_reason && (
              <p className="hero-warn">{snapshot.blocked_reason}</p>
            )}
            <div className="hero-actions">
              {info.active ? (
                <button
                  type="button"
                  className="btn btn-danger"
                  onClick={onStop}
                  disabled={busy === "stop" || busy === "save"}
                >
                  {busy === "stop" ? (
                    <>
                      <Spinner size={14} />
                      {t("action.stopping")}
                    </>
                  ) : (
                    <>
                      <Icon name="power" size={15} />
                      {t("action.stop")}
                    </>
                  )}
                </button>
              ) : (
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={onStart}
                  disabled={busy !== null || !data.binary_path}
                >
                  {busy === "start" ? (
                    <>
                      <Spinner size={14} />
                      {t("action.starting")}
                    </>
                  ) : (
                    <>
                      <Icon name="power" size={15} />
                      {t("action.start")}
                    </>
                  )}
                </button>
              )}
              <button
                type="button"
                className="btn btn-ghost"
                onClick={onTest}
                disabled={!info.ready || busy !== null}
              >
                {busy === "test" ? (
                  <>
                    <Spinner size={14} />
                    {t("action.testing")}
                  </>
                ) : (
                  <>
                    <Icon name="zap" size={15} />
                    {t("action.test")}
                  </>
                )}
              </button>
            </div>
            {!data.binary_path && (
              <p className="hero-warn">{t("toast.binaryMissing")}</p>
            )}
          </div>
        </div>
        <div className="hero-stats">
          <div className="stat">
            <span>{t("metric.bootstrap")}</span>
            <strong>{info.active ? `${pct}%` : "—"}</strong>
          </div>
          <div className="stat">
            <span>{t("metric.uptime")}</span>
            <strong>{info.active ? uptime : "—"}</strong>
          </div>
          <div className="stat">
            <span>{t("metric.lanes")}</span>
            <strong>{lanes}</strong>
          </div>
          <div className="stat">
            <span>{t("metric.mode")}</span>
            <strong>{engineLabel}</strong>
          </div>
        </div>
      </section>

      {data.error && (
        <Notice title={t("notice.attention")}>{data.error}</Notice>
      )}

      <div className="dash-grid">
        <section className="card exit-card">
          <div className="card-head">
            <div>
              <h2>{t("exit.title")}</h2>
              <p>{t("exit.sub")}</p>
            </div>
          </div>
          <div className="exit-body">
            {busy === "test" ? (
              <div className="exit-loading">
                <Spinner size={22} />
                <span>{t("exit.checking")}</span>
              </div>
            ) : exit ? (
              <div className="exit-result">
                <div className="exit-ip-row">
                  <span className="mono exit-ip">{exit.ip}</span>
                  <CopyButton
                    value={exit.ip}
                    label={t("action.copy")}
                    onResult={onCopied}
                  />
                </div>
                <div className="exit-meta">
                  <Badge tone={exitTone}>
                    <Icon
                      name={exitTone === "good" ? "shield" : "alert"}
                      size={12}
                    />
                    {exitBadgeLabel}
                  </Badge>
                  <span className="exit-latency">
                    <Icon name="clock" size={12} />
                    {exit.latency_ms} ms
                  </span>
                </div>
                <p className="exit-note">{exitNote}</p>
              </div>
            ) : exitError ? (
              <div className="exit-error">
                <Icon name="alert" size={18} />
                <div>
                  <strong>{t("exit.failed")}</strong>
                  <p>{exitError}</p>
                </div>
              </div>
            ) : (
              <div className="exit-empty">
                <span className="exit-orb">
                  <Icon name="globe" size={21} />
                </span>
                <p>{info.ready ? t("exit.empty") : t("exit.requires")}</p>
              </div>
            )}
          </div>
        </section>

        <section className="card details-card">
          <div className="card-head">
            <h2>{t("details.title")}</h2>
          </div>
          <dl className="kv">
            <div>
              <dt>{t("details.socks")}</dt>
              <dd>
                <code>{address}</code>
                <CopyButton
                  value={address}
                  label={t("action.copy")}
                  onResult={onCopied}
                />
              </dd>
            </div>
            <div>
              <dt>{t("details.mode")}</dt>
              <dd>{engineLabel}</dd>
            </div>
            <div>
              <dt>{t("details.uptime")}</dt>
              <dd>{info.active ? uptime : "—"}</dd>
            </div>
            <div>
              <dt>{t("details.lanes")}</dt>
              <dd>{lanes}</dd>
            </div>
            <div>
              <dt>{t("details.tun")}</dt>
              <dd data-dim={!activeTun}>{tunLabel}</dd>
            </div>
            <div>
              <dt>{t("details.bridges")}</dt>
              <dd data-dim={!bridgesActive}>{bridgesLabel}</dd>
            </div>
          </dl>
        </section>
      </div>

      <div className="banner" data-tun={activeTun || undefined}>
        <span className="banner-icon">
          <Icon name="shield" size={18} />
        </span>
        <div className="banner-copy">
          <strong>
            {activeTun
              ? data.mobile
                ? t("banner.vpn.title")
                : t("banner.tun.title")
              : t("banner.title")}
          </strong>
          <p>
            {activeTun
              ? data.mobile
                ? t("banner.vpn.body")
                : snapshot?.tun?.kill_switch
                  ? t("banner.tun.body")
                  : t("banner.tun.noKill")
              : t("banner.body")}
          </p>
        </div>
        <button
          type="button"
          className="btn btn-quiet btn-sm"
          onClick={onOpenSettings}
        >
          {t("banner.config")}
          <Icon name="arrowRight" size={14} className="dir-icon" />
        </button>
      </div>

      <section className="card activity-card">
        <div className="card-head">
          <h2>{t("activity.title")}</h2>
          <button type="button" className="link-btn" onClick={onOpenLogs}>
            {t("activity.open")}
            <Icon name="arrowRight" size={13} className="dir-icon" />
          </button>
        </div>
        <div className="activity-log">
          <LogLines
            lines={data.logs.slice(-6)}
            empty={t("activity.empty")}
            compact
          />
        </div>
      </section>
    </div>
  );
}
