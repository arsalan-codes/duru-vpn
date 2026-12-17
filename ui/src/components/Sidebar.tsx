import {
  engineInfo,
  formatUptime,
  stateLabel,
} from "../format";
import { Icon } from "../icons";
import type { IconName } from "../icons";
import type { Key, Lang, Translate } from "../i18n";
import type { Page, UiState } from "../types";
import { CopyButton } from "./ui";

const items: Array<{ page: Page; icon: IconName; label: Key; hint: string }> = [
  { page: "dashboard", icon: "dashboard", label: "nav.dashboard", hint: "1" },
  { page: "settings", icon: "settings", label: "nav.settings", hint: "2" },
  { page: "logs", icon: "terminal", label: "nav.logs", hint: "3" },
];

export function Sidebar({
  t,
  lang,
  onLang,
  page,
  onNavigate,
  data,
  onCopied,
}: {
  t: Translate;
  lang: Lang;
  onLang: (lang: Lang) => void;
  page: Page;
  onNavigate: (page: Page) => void;
  data: UiState;
  onCopied: (ok: boolean) => void;
}) {
  const info = engineInfo(data);
  const snapshot = data.snapshot;
  const settings = data.settings;
  const uptime = formatUptime(t, snapshot?.started_at);
  const address = snapshot?.socks ?? settings.socks_listen;
  const backend = snapshot?.backend || settings.backend;
  const aetherMode = snapshot?.aether_mode || settings.aether_mode;
  const mode =
    backend === "aether"
      ? t(
          aetherMode === "aether-tor"
            ? "engine.mode.aether-tor"
            : aetherMode === "tor-aether"
              ? "engine.mode.tor-aether"
              : "engine.mode.aether",
        )
      : t(`mode.${snapshot?.mode ?? settings.connect_mode}`);
  const lanes = snapshot?.lanes ?? settings.lanes;

  let subtitle: string;
  switch (info.state) {
    case "running":
    case "external":
      subtitle = `${t("side.lanesCount", { n: lanes })} · ${mode}`;
      break;
    case "starting":
      subtitle = t("state.starting.sub");
      break;
    case "blocked":
      subtitle = t("state.blocked.sub");
      break;
    case "error":
      subtitle = t("state.error.sub");
      break;
    default:
      subtitle = t("state.stopped.sub");
  }

  return (
    <aside className="sidebar">
      <div className="side-status" data-state={info.state}>
        <div className="side-status-head">
          <span className="live-dot" data-state={info.state} />
          <span className="side-status-label">{stateLabel(t, info.state)}</span>
          {info.active && (
            <span className="side-status-uptime">{uptime}</span>
          )}
        </div>
        {info.state === "starting" || info.state === "blocked" ? (
          <div className="mini-track">
            <span style={{ width: `${Math.round(info.fraction * 100)}%` }} />
          </div>
        ) : (
          <p className="side-status-sub">{subtitle}</p>
        )}
      </div>

      <nav className="nav" aria-label={t("nav.section")}>
        <div className="nav-section">{t("nav.section")}</div>
        {items.map((item) => (
          <button
            key={item.page}
            type="button"
            className="nav-item"
            data-active={page === item.page}
            aria-current={page === item.page ? "page" : undefined}
            onClick={() => onNavigate(item.page)}
          >
            <Icon name={item.icon} size={17} />
            <span>{t(item.label)}</span>
            <kbd>{item.hint}</kbd>
          </button>
        ))}
      </nav>

      <div className="side-spacer" />

      <div className="side-proxy">
        <div className="side-proxy-head">
          <Icon name="globe" size={13} />
          <span>{t("side.socks")}</span>
        </div>
        <div className="side-proxy-row">
          <code>{address}</code>
          <CopyButton
            value={address}
            label={t("action.copy")}
            onResult={onCopied}
          />
        </div>
      </div>

      <div className="side-foot">
        <div className="lang-switch" role="group">
          <button
            type="button"
            data-active={lang === "en"}
            onClick={() => onLang("en")}
          >
            EN
          </button>
          <button
            type="button"
            data-active={lang === "fa"}
            onClick={() => onLang("fa")}
          >
            فا
          </button>
        </div>
        <span className="side-foot-note">
          {data.demo ? t("preview.note") : t("sidebar.footer")}
        </span>
      </div>
    </aside>
  );
}
