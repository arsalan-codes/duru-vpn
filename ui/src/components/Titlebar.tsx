import { useEffect, useState } from "react";
import { closeWindow, isTauri, minimizeWindow, toggleMaximizeWindow } from "../bridge";
import { Icon } from "../icons";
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
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!isTauri || demo) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const win = getCurrentWindow();
      const sync = () => void win.isMaximized().then(setMaximized).catch(() => {});
      sync();
      const stop = await win.onResized(sync);
      if (cancelled) stop();
      else unlisten = stop;
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [demo]);
  return (
    // Resizable desktop window: edge-drag and maximize/restore work, and
    // the backend remembers the user's chosen size for the next launch.
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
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
          aria-label={t(maximized ? "win.restore" : "win.maximize")}
          title={t(maximized ? "win.restore" : "win.maximize")}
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
