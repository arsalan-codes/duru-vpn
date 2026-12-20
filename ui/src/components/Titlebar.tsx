import {
  closeWindow,
  minimizeWindow,
  toggleMaximizeWindow,
} from "../bridge";
import { Icon, Logo } from "../icons";
import type { Translate } from "../i18n";

export function Titlebar({
  t,
  version,
  demo,
  state,
}: {
  t: Translate;
  version: string;
  demo: boolean;
  state: string;
}) {
  return (
    <header
      className="titlebar"
      data-tauri-drag-region
      onDoubleClick={(event) => {
        const target = event.target as HTMLElement;
        if (target.hasAttribute("data-tauri-drag-region")) {
          void toggleMaximizeWindow();
        }
      }}
    >
      <div className="titlebar-brand" data-tauri-drag-region>
        <span className="titlebar-logo" data-tauri-drag-region>
          <Logo size={18} />
        </span>
        <span className="titlebar-name" data-tauri-drag-region>
          Duru VPN
        </span>
        <span className="titlebar-version">v{version}</span>
        {demo && <span className="titlebar-preview">{t("preview")}</span>}
      </div>
      <div className="titlebar-drag" data-tauri-drag-region />
      <span
        className="titlebar-state"
        data-state={state}
        data-tauri-drag-region
      >
        <span className="live-dot" data-state={state} />
      </span>
      {!demo && <div className="window-controls">
        <button
          type="button"
          className="window-btn"
          aria-label={t("win.minimize")}
          title={t("win.minimize")}
          onClick={() => void minimizeWindow()}
        >
          <Icon name="winMin" size={13} />
        </button>
        <button
          type="button"
          className="window-btn"
          aria-label={t("win.maximize")}
          title={t("win.maximize")}
          onClick={() => void toggleMaximizeWindow()}
        >
          <Icon name="winMax" size={12} />
        </button>
        <button
          type="button"
          className="window-btn window-close"
          aria-label={t("win.close")}
          title={t("win.close")}
          onClick={() => void closeWindow()}
        >
          <Icon name="x" size={14} />
        </button>
      </div>}
    </header>
  );
}
