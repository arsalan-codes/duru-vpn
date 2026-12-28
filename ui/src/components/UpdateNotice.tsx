import { useCallback, useEffect, useRef, useState } from "react";
import { isTauri, native } from "../bridge";
import { Icon } from "../icons";
import { tr } from "../i18n";
import type { UpdateInfo } from "../types";
import {
  UPDATE_DOWNLOAD_URL,
  dismissNotice,
  loadNoticeState,
  recordCheckResult,
  saveNoticeState,
  shouldCheck,
  shouldShowNotice,
  snoozeNotice,
  summarizeNotes,
  type UpdateNoticeState,
} from "../updatenotice";

/** Sample card for browser previews: open the UI with ?demo-update. */
function demoInfo(version: string): UpdateInfo {
  return {
    tag: "v0.9.12-1",
    name: "Duru VPN v0.9.12-1",
    available: true,
    current: `v${version}-1`,
    file: "duru-vpn-0.9.12-arm64-v8a.apk",
    size: 114_000_000,
    published_at: new Date().toISOString(),
    url: "https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.12-1",
    notes: [
      tr("## Highlights"),
      tr("- **Update notice** inside the app when a new version is out"),
      tr("- Faster reconnect after Pause and smarter server testing"),
      tr("- Fixes for TUN on Windows and Lantern chaining"),
    ].join("\n"),
  };
}

/**
 * Compact, non-blocking "new version" card shown shortly after launch.
 * The check runs in the background, at most every few hours, and any
 * network failure is silent. Closing silences that version; "Later"
 * snoozes it for a day; the next release shows again.
 */
export function UpdateNotice({
  version,
  demo,
  onOpenUpdates,
}: {
  version: string;
  demo?: boolean;
  /** Open the in-app updater (Settings → App updates) instead of the web. */
  onOpenUpdates?: () => void;
}) {
  const [state, setState] = useState<UpdateNoticeState>(() =>
    loadNoticeState(),
  );
  const [visible, setVisible] = useState(false);
  const checking = useRef(false);
  const stateRef = useRef(state);
  stateRef.current = state;

  const persist = useCallback((next: UpdateNoticeState) => {
    stateRef.current = next;
    saveNoticeState(next);
    setState(next);
  }, []);

  const check = useCallback(async () => {
    if (checking.current || !shouldCheck(stateRef.current, Date.now())) return;
    checking.current = true;
    try {
      let info: UpdateInfo;
      if (isTauri) {
        info = await native<UpdateInfo>("check_update");
      } else if (demo && window.location.search.includes("demo-update")) {
        info = demoInfo(version);
      } else {
        return;
      }
      persist(recordCheckResult(stateRef.current, info, Date.now()));
    } catch {
      // Offline or GitHub unreachable: stay silent, retry after the interval.
      persist({ ...stateRef.current, lastCheckAt: Date.now() });
    } finally {
      checking.current = false;
    }
  }, [demo, persist, version]);

  useEffect(() => {
    // Let the app settle first; never slow down entry or connecting.
    const timer = window.setTimeout(() => void check(), 2500);
    const onVisible = () => {
      if (!document.hidden) void check();
    };
    const interval = window.setInterval(() => void check(), 30 * 60 * 1000);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearTimeout(timer);
      window.clearInterval(interval);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [check]);

  const show = shouldShowNotice(state, version, Date.now());

  useEffect(() => {
    if (!show) {
      setVisible(false);
      return;
    }
    // Slide in gently instead of popping over the first screen.
    const timer = window.setTimeout(() => setVisible(true), 350);
    return () => window.clearTimeout(timer);
  }, [show, state.pending?.tag]);

  if (!show || !state.pending) return null;
  const pending = state.pending;
  const highlights = summarizeNotes(pending.notes, 2);
  const prettyTag = pending.tag.replace(/-\d+$/, "");

  const download = () => {
    persist(snoozeNotice(stateRef.current, pending.tag, Date.now()));
    if (isTauri && onOpenUpdates) {
      // The in-app updater downloads, verifies and installs the right
      // asset for this platform; the web page is only a fallback.
      onOpenUpdates();
    } else if (isTauri) {
      void native("open_page", { page: "download", body: "" }).catch(
        () => undefined,
      );
    } else {
      window.open(UPDATE_DOWNLOAD_URL, "_blank", "noopener");
    }
  };

  return (
    <div
      className="update-notice"
      data-visible={visible || undefined}
      role="status"
      aria-live="polite"
    >
      <span className="update-notice-icon" aria-hidden="true">
        <Icon name="download" size={19} />
      </span>
      <div className="update-notice-copy">
        <div className="update-notice-title">
          <strong>{tr("Update available")}</strong>
          <span className="update-notice-tag">{prettyTag}</span>
        </div>
        <p>
          {tr("Duru VPN {version} is ready — you are on {current}.", {
            version: prettyTag.replace(/^v/, ""),
            current: version,
          })}
        </p>
        {highlights.length > 0 && (
          <ul className="update-notice-notes">
            {highlights.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        )}
        <div className="update-notice-actions">
          <button
            type="button"
            className="btn btn-primary update-notice-download"
            onClick={download}
          >
            <Icon name="download" size={15} />
            {tr("Download")}
          </button>
          <button
            type="button"
            className="btn btn-quiet"
            onClick={() =>
              persist(snoozeNotice(stateRef.current, pending.tag, Date.now()))
            }
          >
            {tr("Later")}
          </button>
        </div>
      </div>
      <button
        type="button"
        className="update-notice-close"
        aria-label={tr("Dismiss update {tag}", { tag: prettyTag })}
        title={tr("Don't show this version again")}
        onClick={() => persist(dismissNotice(stateRef.current, pending.tag))}
      >
        <Icon name="x" size={15} />
      </button>
    </div>
  );
}
