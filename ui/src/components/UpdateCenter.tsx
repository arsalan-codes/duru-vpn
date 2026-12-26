import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { isTauri, native, onUpdateProgress } from "../bridge";
import { updateCopy } from "../platform";
import { Icon } from "../icons";
import { language, tr } from "../i18n";
import { Switch } from "./ui";
import {
  loadNoticeState,
  recordCheckResult,
  saveNoticeState,
} from "../updatenotice";
import type {
  PendingDownload,
  UpdateHistoryItem,
  UpdateInfo,
  UpdateProgress,
  UiState,
} from "../types";

const CACHE_MS = 10 * 60 * 1000;
let cached: { info: UpdateInfo; at: number } | null = null;

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

function message(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return tr("Something went wrong. Try again.");
}

function formatBytes(bytes?: number): string {
  if (!bytes || bytes <= 0) return "";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 || unit === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

function formatDate(value?: string): string {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleDateString(language() === "fa" ? "fa-IR" : undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
}

function formatAge(at: number | null): string {
  if (!at) return "";
  const seconds = Math.max(0, Math.floor((Date.now() - at) / 1000));
  if (seconds < 10) return tr("just now");
  if (seconds < 60) return tr("{n}s ago", { n: seconds });
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? tr("{n}m ago", { n: minutes }) : tr("{n}h ago", { n: Math.floor(minutes / 60) });
}

function inline(text: string, prefix: string): ReactNode[] {
  return text
    .split(/(`[^`]+`|\*\*[^*]+\*\*)/g)
    .filter(Boolean)
    .map((part, index) => {
      if (part.length > 1 && part.startsWith("`") && part.endsWith("`")) {
        return <code key={`${prefix}-${index}`}>{part.slice(1, -1)}</code>;
      }
      if (part.length > 4 && part.startsWith("**") && part.endsWith("**")) {
        return <strong key={`${prefix}-${index}`}>{part.slice(2, -2)}</strong>;
      }
      return part;
    });
}

/** Minimal markdown renderer for GitHub release notes (no raw HTML). */
function ReleaseNotes({ notes }: { notes?: string }) {
  const text = (notes || "")
    .replace(/\r\n?/g, "\n")
    .replace(/<!--[\s\S]*?-->/g, "")
    .trim();
  if (!text) {
    return (
      <p className="update-hint">
        {tr("No release notes were published for this version.")}
      </p>
    );
  }
  const blocks: ReactNode[] = [];
  let list: string[] = [];
  let code: string[] | null = null;
  const flushList = () => {
    if (!list.length) return;
    const index = blocks.length;
    blocks.push(
      <ul key={`ul-${index}`}>
        {list.map((item, i) => (
          <li key={i}>{inline(item, `li-${index}-${i}`)}</li>
        ))}
      </ul>,
    );
    list = [];
  };
  for (const raw of text.split("\n")) {
    const line = raw.trimEnd();
    const trimmed = line.trim();
    if (code) {
      if (trimmed.startsWith("```")) {
        blocks.push(<pre key={`pre-${blocks.length}`}>{code.join("\n")}</pre>);
        code = null;
      } else {
        code.push(raw);
      }
      continue;
    }
    if (trimmed.startsWith("```")) {
      flushList();
      code = [];
      continue;
    }
    if (!trimmed) {
      flushList();
      continue;
    }
    if (/^#{1,6}\s/.test(trimmed)) {
      flushList();
      const index = blocks.length;
      blocks.push(
        <h4 key={`h-${index}`}>
          {inline(trimmed.replace(/^#{1,6}\s+/, ""), `h-${index}`)}
        </h4>,
      );
      continue;
    }
    const bullet =
      trimmed.match(/^[-*+]\s+(.*)$/) || trimmed.match(/^\d+[.)]\s+(.*)$/);
    if (bullet) {
      list.push(bullet[1]);
      continue;
    }
    flushList();
    const index = blocks.length;
    blocks.push(<p key={`p-${index}`}>{inline(trimmed, `p-${index}`)}</p>);
  }
  if (code) blocks.push(<pre key={`pre-${blocks.length}`}>{code.join("\n")}</pre>);
  flushList();
  return <div className="update-notes">{blocks}</div>;
}

function ReleaseCard({
  item,
  latest,
}: {
  item: UpdateHistoryItem;
  latest: boolean;
}) {
  const [open, setOpen] = useState(Boolean(item.current || latest));
  const date = formatDate(item.published_at);
  return (
    <article className="update-release" data-open={open || undefined}>
      <button
        type="button"
        className="update-release-head"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        <span className="update-release-tag">{item.tag}</span>
        {date && <span className="update-release-date">{date}</span>}
        {!date && <span className="update-release-date" />}
        {item.current && (
          <span className="update-release-badge">{tr("Installed")}</span>
        )}
        {latest && !item.current && (
          <span className="update-release-badge update-release-badge-new">
            {tr("Latest")}
          </span>
        )}
        <Icon name={open ? "chevronDown" : "chevronRight"} size={16} />
      </button>
      {open && (
        <div className="update-release-body">
          <ReleaseNotes notes={item.notes} />
        </div>
      )}
    </article>
  );
}

function demoInfo(version: string): UpdateInfo {
  const now = Date.now();
  const date = (days: number) =>
    new Date(now - days * 86_400_000).toISOString();
  const notes = [
    tr("## Highlights"),
    tr("- **Revamped updater** with live download percentage and stage tracking"),
    tr("- Release history with an inline changelog"),
    "",
    tr("## Fixes"),
    tr("- `Aether -> Proton` chains survive transient agent restrictions (86104)"),
    tr("- The compact shell now spans the full window width on the right edge"),
    "",
    "```",
    "duru-vpn core --config /etc/duru-vpn/config.toml",
    "```",
  ].join("\n");
  const next = "0.9.0-1";
  return {
    tag: `v${next}`,
    name: `Duru VPN v${next}`,
    available: true,
    current: `v${version}-1`,
    file: `duru-vpn-${next}-x86_64.pkg.tar.zst`,
    size: 96_400_000,
    published_at: date(0),
    notes,
    history: [
      {
        tag: `v${next}`,
        name: `Duru VPN v${next}`,
        published_at: date(0),
        notes,
      },
      {
        tag: `v${version}-1`,
        name: `Duru VPN v${version}-1`,
        published_at: date(1),
        current: true,
        notes:
          tr("- Proton guest enrollment and server directory fixes\n- Reliable session refresh on HTTP 401"),
      },
      {
        tag: "v0.8.2-1",
        name: "Duru VPN v0.8.2-1",
        published_at: date(2),
        notes: tr("- Android TV device sign-in identity fix"),
      },
      {
        tag: "v0.8.1-1",
        name: "Duru VPN v0.8.1-1",
        published_at: date(3),
        notes: tr("- Accepted external-vpn identity for device sign-in"),
      },
    ],
  };
}

export function UpdateCenter({ data }: { data: UiState }) {
  const [info, setInfo] = useState<UpdateInfo | null>(cached?.info ?? null);
  const [checkedAt, setCheckedAt] = useState<number | null>(cached?.at ?? null);
  const [checking, setChecking] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [paused, setPaused] = useState(false);
  const [pending, setPending] = useState<PendingDownload | null>(null);
  const [autoCheck, setAutoCheck] = useState(
    () => loadNoticeState().autoCheck,
  );

  const changeAutoCheck = useCallback((value: boolean) => {
    setAutoCheck(value);
    saveNoticeState({ ...loadNoticeState(), autoCheck: value });
  }, []);
  const alive = useRef(true);
  const checkingRef = useRef(false);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  useEffect(() => {
    let stop: (() => void) | undefined;
    let cancelled = false;
    void onUpdateProgress((next) => {
      if (alive.current) setProgress(next);
    })
      .then((unlisten) => {
        if (cancelled) unlisten();
        else stop = unlisten;
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      stop?.();
    };
  }, []);

  const check = useCallback(
    async (force = false) => {
      if (checkingRef.current) return;
      if (!force && cached && Date.now() - cached.at < CACHE_MS) {
        setInfo(cached.info);
        setCheckedAt(cached.at);
        return;
      }
      checkingRef.current = true;
      setChecking(true);
      setError(null);
      setDone(false);
      setProgress(null);
      try {
        let result: UpdateInfo;
        if (!isTauri) {
          await sleep(600);
          result = demoInfo(data.version);
        } else {
          result = await native<UpdateInfo>("check_update");
        }
        if (!alive.current) return;
        // Keep the startup notice in sync with manual checks.
        saveNoticeState(
          recordCheckResult(loadNoticeState(), result, Date.now()),
        );
        cached = { info: result, at: Date.now() };
        setInfo(result);
        setCheckedAt(cached.at);
      } catch (err) {
        if (alive.current) setError(message(err));
      } finally {
        checkingRef.current = false;
        if (alive.current) setChecking(false);
      }
    },
    [data.version],
  );

  useEffect(() => {
    {
      void native<PendingDownload | null>("update_download_state")
        .then((value) => { if (alive.current) setPending(value); })
        .catch(() => undefined);
    }
    if (!cached) void check(false);
    // Auto-check once when the panel opens; the result is cached for 10 minutes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const install = useCallback(async () => {
    if (!info?.available || installing) return;
    setInstalling(true);
    setPaused(false);
    setDone(false);
    setError(null);
    setProgress({
      stage: "downloading",
      downloaded: 0,
      total: info.size ?? 0,
      percent: 0,
    });
    try {
      if (!isTauri) {
        const total = 42_500_000;
        for (let percent = 0; percent <= 100; percent += 4) {
          if (!alive.current) return;
          setProgress({
            stage: "downloading",
            downloaded: Math.round((total * percent) / 100),
            total,
            percent,
          });
          await sleep(85);
        }
        setProgress({ stage: "verifying", downloaded: total, total, percent: 100 });
        await sleep(650);
        setProgress({ stage: "installing", downloaded: total, total, percent: 100 });
        await sleep(900);
        setProgress({ stage: "done", downloaded: total, total, percent: 100 });
      } else {
        await native("install_update", { tag: info.tag });
        setProgress((current) =>
          current?.stage === "done"
            ? current
            : { stage: "done", downloaded: 1, total: 1, percent: 100 },
        );
      }
      if (alive.current) setDone(true);
    } catch (err) {
      if (!alive.current) return;
      const text = message(err);
      if (text === "download-paused") {
        setPaused(true);
        setError(null);
      } else if (text === "download-cancelled") {
        setProgress(null);
        setPending(null);
        setError(null);
      } else {
        setError(text);
      }
    } finally {
      if (alive.current) setInstalling(false);
    }
  }, [info, installing]);

  const pauseDownload = useCallback(() => {
    if (isTauri) void native("pause_update").catch(() => undefined);
  }, []);
  const cancelDownload = useCallback(async () => {
    if (isTauri) {
      await native("cancel_update").catch(() => undefined);
      if (!installing) {
        setPending(null);
        setProgress(null);
        setPaused(false);
      }
    }
  }, [installing]);

  const openRelease = () => {
    if (!isTauri) return;
    void native("open_page", { page: "release", body: "" }).catch((err) =>
      setError(message(err)),
    );
  };

  const history: UpdateHistoryItem[] = info?.history?.length
    ? info.history
    : info
      ? [
          {
            tag: info.tag,
            name: info.name,
            published_at: info.published_at,
            notes: info.notes,
            url: info.url,
            current: !info.available,
          },
        ]
      : [];
  const currentTag = info?.current || `v${data.version}-1`;
  const stage = progress?.stage ?? "idle";
  const percent = Math.max(0, Math.min(100, Math.round(progress?.percent ?? 0)));
  const copy = updateCopy(data.platform);
  const stageLabels: Record<string, string> = {
    downloading: tr("Downloading update"),
    verifying: tr("Verifying checksum and release digest"),
    installing: copy.installing,
    done: copy.done,
  };
  const steps = [
    { key: "downloading", label: tr("Download") },
    { key: "verifying", label: tr("Verify") },
    { key: "installing", label: tr("Install") },
  ];
  const activeStep =
    stage === "done" || stage === "verifying" || stage === "installing"
      ? stage === "done"
        ? steps.length
        : stepIndex(steps, stage)
      : 0;
  const pillTone = checking
    ? "busy"
    : installing
      ? "new"
      : info?.available
        ? "new"
        : info
          ? "ok"
          : "muted";
  const pillText = checking
    ? tr("Checking…")
    : installing
      ? `${percent}%`
      : info?.available
        ? tr("Update available")
        : info
          ? tr("Up to date")
          : tr("Not checked");

  return (
    <div className="update-center">
      <div className="update-hero">
        <div className="update-hero-top">
          <span className="update-hero-icon">
            <Icon name="download" size={20} />
          </span>
          <div className="update-hero-copy">
            <h2>{tr("App updates")}</h2>
            <p>
              {tr("Installed Duru VPN")} <strong>{data.version}</strong>
              {checkedAt ? tr(" · checked {age}", { age: formatAge(checkedAt) }) : ""}
            </p>
          </div>
          <span className="update-pill" data-tone={pillTone}>
            {checking && <span className="update-spinner" aria-hidden="true" />}
            {pillText}
          </span>
        </div>
        <div className="update-actions">
          <button
            type="button"
            className="btn btn-primary"
            disabled={checking || installing}
            onClick={() => void check(true)}
          >
            <Icon name="download" size={15} />
            {checking ? tr("Checking…") : info ? tr("Check again") : tr("Check for updates")}
          </button>
          <button
            type="button"
            className="btn btn-quiet"
            onClick={openRelease}
            disabled={!isTauri}
          >
            <Icon name="external" size={14} />
            {tr("Releases page")}
          </button>
        </div>
        <div className="update-auto">
          <div className="update-auto-copy">
            <strong>{tr("Check automatically")}</strong>
            <p>
              {tr("Show a small notice in the app when a new version is out. Checked at most every 6 hours; no personal data is sent.")}
            </p>
          </div>
          <Switch
            checked={autoCheck}
            onChange={changeAutoCheck}
            label={tr("Check for updates automatically")}
          />
        </div>
      </div>

      {error && (
        <p className="field-error update-error" role="alert">
          {error}
        </p>
      )}

      {pending && !installing && !paused && (
        <div className="update-card" data-available="true">
          <p>
            <strong>{tr("Paused download")}</strong>{" "}
            <span dir="ltr">{pending.file}</span>
            {" · "}
            <span dir="ltr">{formatBytes(pending.downloaded)} / {formatBytes(pending.total)}</span>
            {" "}{tr("already downloaded. Resume continues from there instead of starting over.")}
          </p>
          <div className="update-actions">
            <button type="button" className="btn btn-primary" disabled={!info?.available}
              onClick={() => void install()}>
              {tr("Resume download")}
            </button>
            <button type="button" className="btn btn-quiet" onClick={() => void cancelDownload()}>
              {tr("Discard partial download")}
            </button>
          </div>
        </div>
      )}

      {info?.available && (
        <div className="update-card" data-available="true">
          <div className="update-versions">
            <span className="update-version">{currentTag}</span>
            <Icon name="arrowRight" size={14} />
            <span className="update-version" data-new="true">
              {info.tag}
            </span>
          </div>
          <div className="update-meta">
            {info.published_at && (
              <span>
                <Icon name="clock" size={13} />
                {formatDate(info.published_at)}
              </span>
            )}
            {info.size ? (
              <span>
                <Icon name="layers" size={13} />
                {formatBytes(info.size)}
              </span>
            ) : null}
            <span className="mono">{info.file}</span>
          </div>
          <ReleaseNotes notes={info.notes} />
          <p className="update-hint">
            {tr("Disconnect before installing. {hint} Every download is verified against SHA256SUMS and the GitHub release digest before the installer opens.", { hint: copy.hint })}
          </p>
          {!installing && stage !== "done" && (
            <div className="update-install">
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => void install()}
                disabled={installing}
              >
                <Icon name="download" size={16} />
                {pending && pending.tag === info.tag ? tr("Resume download") : copy.action}
              </button>
            </div>
          )}
        </div>
      )}

      {progress && (
        <div className="update-progress" role="status" aria-live="polite">
          <div className="update-progress-head">
            <span>{stageLabels[stage] ?? tr("Working…")}</span>
            <strong>{percent}%</strong>
          </div>
          <div
            className="update-bar"
            role="progressbar"
            aria-label={tr("Update progress")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent}
          >
            <span style={{ width: `${percent}%` }} />
          </div>
          <div className="update-steps">
            {steps.map((step, index) => (
              <span
                key={step.key}
                className="update-step"
                data-state={
                  index < activeStep
                    ? "done"
                    : index === activeStep
                      ? "active"
                      : "todo"
                }
              >
                {index < activeStep && <Icon name="check" size={12} />}
                {step.label}
              </span>
            ))}
          </div>
          {stage === "downloading" && (
            <div className="update-progress-meta">
              {formatBytes(progress.downloaded)}
              {progress.total ? ` / ${formatBytes(progress.total)}` : ""}
              {progress.speed_bps ? ` · ${formatBytes(progress.speed_bps)}/s` : ""}
              {progress.speed_bps && progress.total && progress.downloaded != null
                ? " · " + tr("about {n}s left", {
                    n: Math.max(1, Math.round((progress.total - progress.downloaded) / progress.speed_bps)),
                  })
                : ""}
              {!!progress.resumed_from && !progress.restarted
                ? " · " + tr("resumed from {size}", { size: formatBytes(progress.resumed_from) })
                : ""}
              {progress.restarted
                ? " · " + tr("the server did not allow resuming, so the download restarted from the beginning")
                : ""}
            </div>
          )}
          {installing && stage === "downloading" && (
            <div className="update-actions">
              <button type="button" className="btn btn-quiet" onClick={pauseDownload}>
                {tr("Pause download")}
              </button>
              <button type="button" className="btn btn-quiet" onClick={() => void cancelDownload()}>
                {tr("Cancel download")}
              </button>
            </div>
          )}
          {paused && !installing && (
            <div className="update-actions">
              <span className="update-hint">{tr("Download paused. The partial file is kept on this device.")}</span>
              <button type="button" className="btn btn-primary" onClick={() => void install()}>
                {tr("Resume download")}
              </button>
              <button type="button" className="btn btn-quiet" onClick={() => void cancelDownload()}>
                {tr("Discard partial download")}
              </button>
            </div>
          )}
          {done && stage === "done" && (
            <p className="update-hint">
              {copy.finished}
            </p>
          )}
        </div>
      )}

      <div className="update-history">
        <h3>{tr("Release history")}</h3>
        {history.length === 0 && (
          <p className="update-hint">
            {checking
              ? tr("Loading release history…")
              : tr("Check for updates to load the changelog.")}
          </p>
        )}
        {history.map((item, index) => (
          <ReleaseCard key={`${item.tag}-${index}`} item={item} latest={index === 0} />
        ))}
      </div>
    </div>
  );
}

function stepIndex(steps: { key: string }[], stage: string): number {
  const index = steps.findIndex((step) => step.key === stage);
  return index < 0 ? 0 : index;
}
