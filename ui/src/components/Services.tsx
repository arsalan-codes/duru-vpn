import { RouteIcon } from "./RouteIcon";
import { ConfirmAction } from "./ui";
import {
  serverRows,
  splitSleeping,
  classifyInput,
  inputKindLabel,
  statusLabel,
  reasonLabel,
  agoLabel,
  usageSummary,
  expiryState,
  daysLeft,
  type Sample,
  type Feed,
  type Health,
} from "../servers";
import { useEffect, useState, useMemo, useRef } from "react";
import { flag } from "../countries";
import { isTauri, native } from "../bridge";
import { UpdateCenter } from "./UpdateCenter";
import { language, tr } from "../i18n";

export { native };
type Catalog = {
  feeds: Feed[];
  revision: number;
  automatic: boolean | null;
  samples: Sample[];
  health?: Health[];
  active: [number, number];
  fallback: boolean;
};
type Preview = {
  kind: string;
  count: number;
  names: string[];
  cores: Record<string, number>;
  skipped: number;
  remote: boolean;
  duplicate: number | null;
};
type ProbeReply = {
  samples: Sample[];
  health: Health[];
  tested: number;
  remaining: number;
  outage: boolean;
  paused: boolean;
};
export const proxyKinds = ["subscription", "xray", "sing-box"] as const;
export const library = (
  kind: string,
  action = "list",
  input = "",
  at = [0, 0],
) => native<Catalog>("server_library", { kind, action, input, at });

// servers.ts is a pure module imported directly by the node tests, so it
// must not import i18n (whose extensionless imports node cannot resolve).
// Its display labels (statusLabel/reasonLabel/inputKindLabel/agoLabel)
// are therefore translated here, at the display point; every label they
// can return has an entry in fa-parts/services.ts.
function agoText(unixSeconds: number): string {
  const label = agoLabel(unixSeconds);
  const match = /^(\d+) (min|h|d) ago$/.exec(label);
  if (!match) return label === "never" ? tr("never") : tr("just now");
  const n = match[1];
  return match[2] === "min"
    ? tr("{n} min ago", { n })
    : match[2] === "h"
      ? tr("{n} h ago", { n })
      : tr("{n} d ago", { n });
}

/** Translate a display label produced by servers.ts. The cases are
 *  spelled out so every dictionary entry is a literal tr() call that
 *  tests/i18n.test.mjs can see; unknown backend reasons pass through. */
function labelText(label: string): string {
  switch (label) {
    case "Not tested yet": return tr("Not tested yet");
    case "Checking…": return tr("Checking…");
    case "Healthy": return tr("Healthy");
    case "Slow": return tr("Slow");
    case "Unstable": return tr("Unstable");
    case "Sleeping": return tr("Sleeping");
    case "name lookup failed": return tr("name lookup failed");
    case "server unreachable": return tr("server unreachable");
    case "TLS failed": return tr("TLS failed");
    case "handshake failed": return tr("handshake failed");
    case "no HTTP response": return tr("no HTTP response");
    case "timed out": return tr("timed out");
    case "Subscription link": return tr("Subscription link");
    case "Server JSON": return tr("Server JSON");
    case "Encoded subscription": return tr("Encoded subscription");
    case "Single server config": return tr("Single server config");
    case "Server configs": return tr("Server configs");
    default: return label;
  }
}

function LiveServers({
  kind,
  c,
  busy,
  run,
}: {
  kind: string;
  c: Catalog;
  busy: boolean;
  run: (action: string, value?: string, at?: number[]) => Promise<boolean>;
}) {
  const [list, setList] = useState(-1);
  const [sort, order] = useState("best"),
    [query, filter] = useState("");
  const [samples, updateSamples] = useState(
    () => new Map(c.samples.map((s) => [s.id.join(","), s])),
  );
  const [health, updateHealth] = useState(
    () => new Map((c.health ?? []).map((h) => [h.id.join(","), h])),
  );
  const [status, info] = useState("");
  const [testing, setTesting] = useState(false);
  const [checking, setChecking] = useState("");
  const cancel = useRef(false);
  const running = useRef(false);
  const total = c.feeds.reduce((sum, f) => sum + f.names.length, 0);

  function merge(reply: ProbeReply) {
    updateSamples((old) => {
      const next = new Map(old);
      for (const s of reply.samples) next.set(s.id.join(","), s);
      return next;
    });
    updateHealth((old) => {
      const next = new Map(old);
      for (const h of reply.health) next.set(h.id.join(","), h);
      return next;
    });
  }

  // One testing sweep, chunk by chunk, with progress and cancellation.
  // The backend decides who is due (unknown, stale, suspended past
  // backoff); fresh and sleeping servers are not retested endlessly.
  async function sweep(mode: "round" | "suspended") {
    if (running.current) return;
    running.current = true;
    cancel.current = false;
    setTesting(true);
    const token = Date.now();
    let done = 0,
      planned = 0;
    try {
      for (;;) {
        const reply = await native<ProbeReply>("server_library", {
          kind,
          action: "probe_round",
          input: mode,
          at: [c.revision, token],
        });
        if (reply.paused) {
          info(tr("Testing is paused while Pause is on."));
          break;
        }
        merge(reply);
        done += reply.tested;
        planned = Math.max(planned, done + reply.remaining);
        if (reply.outage) {
          info(tr("Network unreachable — testing skipped, servers unchanged."));
          break;
        }
        if (!reply.remaining) {
          info(
            done
              ? done === 1
                ? tr("Checked {n} server.", { n: done })
                : tr("Checked {n} servers.", { n: done })
              : tr("All results are fresh."),
          );
          break;
        }
        info(tr("Checking {done} of {planned}…", { done, planned }));
        if (cancel.current) {
          info(tr("Testing cancelled after {n} servers.", { n: done }));
          break;
        }
      }
    } catch (e) {
      info(String(e));
    } finally {
      running.current = false;
      setTesting(false);
    }
  }

  async function retest(i: number, j: number) {
    if (running.current) return;
    running.current = true;
    setChecking(i + "," + j);
    try {
      const reply = await native<ProbeReply>("server_library", {
        kind,
        action: "probe_one",
        input: "",
        at: [i, j],
      });
      merge(reply);
      if (reply.outage) info(tr("Network unreachable — testing skipped."));
    } catch (e) {
      info(String(e));
    } finally {
      running.current = false;
      setChecking("");
    }
  }

  // After import/refresh (this component remounts on revision change)
  // run one due-only round. Afterwards, a light periodic check revisits
  // only top and stale servers; there is no endless 30-second loop.
  useEffect(() => {
    const now = Date.now() / 1000;
    const due = (c.health ?? []).some(
      (h) =>
        h.status === "unknown" ||
        (h.status === "suspended" && now >= h.next_test_at) ||
        (h.status !== "suspended" && now - h.time >= 300),
    );
    if (due) void sweep("round");
    const timer = window.setInterval(() => {
      if (document.hidden || running.current) return;
      void native<ProbeReply>("server_library", {
        kind,
        action: "probe_round",
        input: "periodic",
        at: [c.revision, Date.now()],
      })
        .then((reply) => {
          if (!reply.paused && !reply.outage) merge(reply);
        })
        .catch(() => undefined);
    }, 60000);
    return () => {
      cancel.current = true;
      window.clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [kind, c.revision]);

  const rows = useMemo(
    () => serverRows(c.feeds, samples, query, sort, list, health),
    [c.feeds, samples, query, sort, list, health],
  );
  const { awake, sleeping } = splitSleeping(rows);

  const renderRow = ({ i, j, key, name, core, protocol, sample: s, health: h }: (typeof rows)[number]) => {
    const active = c.automatic !== true && key === c.active.join(",");
    const latency = s?.latency ?? h?.latency;
    const ping = s?.ping ?? h?.ping;
    return (
      <div className="server-row" key={key}>
        <button
          type="button"
          disabled={busy}
          aria-pressed={active}
          onClick={() => run("select", "", [i, j])}
          style={{
            display: "grid",
            gap: ".25rem",
            textAlign: "left",
            background: "none",
            border: 0,
            color: "inherit",
            cursor: "pointer",
            padding: 0,
          }}
        >
          <strong>{name}</strong>
          <small>
            {protocol && <span className="proto-badge">{protocol}</span>}
            {core && <><RouteIcon name={core}/>{core === "xray" ? "Xray" : "sing-box"} · </>}
            {tr("List {n}", { n: i + 1 })} · #{j + 1}
            {active ? " · " + tr("Selected") : ""}
          </small>
          <span>
            {checking === key
              ? tr("Checking…")
              : h
                ? labelText(statusLabel(h.status)) +
                  (h.status === "suspended" && h.reason
                    ? " · " + labelText(reasonLabel(h.reason))
                    : "") +
                  (h.status === "suspended"
                    ? " · " + tr("last worked {ago}", { ago: agoText(h.last_ok) })
                    : "")
                : tr("Pending")}
            {latency != null
              ? " · " + tr("Ping {ping} ms · Latency {latency} ms", { ping: String(ping), latency })
              : h && h.status !== "unknown" && h.status !== "suspended" && h.reason
                ? " · " + labelText(reasonLabel(h.reason))
                : ""}
          </span>
        </button>
        <button
          type="button"
          className="btn btn-quiet"
          style={{ justifySelf: "start" }}
          disabled={busy || testing || checking === key}
          onClick={() => void retest(i, j)}
        >
          {tr("Retest")}
        </button>
      </div>
    );
  };

  return (
    <>
      <label className="hint">
        {tr("Server choice")}
        <select
          className="input"
          disabled={busy}
          value={c.automatic == null ? "inherit" : String(c.automatic)}
          onChange={(e) => run("automatic", e.target.value)}
        >
          <option value="inherit">{tr("Follow connection mode")}</option>
          <option value="true">{tr("Automatic · fastest healthy")}</option>
          <option value="false">{tr("Manual · selected server")}</option>
        </select>
      </label>
      <p className="hint">
        {tr("Auto uses healthy servers only, ranked by response time, variation and failures. Dead servers sleep with growing retry delays instead of being retested constantly. Tap a row to pin it manually; a manual choice always overrides sleeping.")}
      </p>
      {c.feeds.length > 1 && <div className="sub-filters" role="group" aria-label={tr("Filter by list")}>
        <button aria-pressed={list === -1} onClick={() => setList(-1)}>{tr("All · {n}", { n: total })}</button>
        {c.feeds.map((feed, i) => <button key={i} aria-pressed={list === i}
          onClick={() => setList(i)}>{tr("List {n} · {count}", { n: i + 1, count: feed.names.length })}</button>)}
      </div>}
      <input
        className="input"
        type="search"
        placeholder={tr("Find a server or core")}
        aria-label={tr("Find a server")}
        value={query}
        onChange={(e) => filter(e.target.value)}
      />
      <div className="server-sort">
        <select
          className="input"
          value={sort}
          aria-label={tr("Sort servers")}
          onChange={(e) => order(e.target.value)}
        >
          <option value="best">{tr("Best first")}</option>
          <option value="ping">{tr("Ping")}</option>
          <option value="latency">{tr("Latency")}</option>
          <option value="name">{tr("Name")}</option>
          <option value="original">{tr("Import order")}</option>
        </select>
        {testing ? (
          <button
            className="btn btn-quiet"
            onClick={() => {
              cancel.current = true;
            }}
          >
            {tr("Cancel testing")}
          </button>
        ) : (
          <button
            className="btn btn-quiet"
            disabled={busy}
            onClick={() => void sweep("round")}
          >
            {tr("Test now")}
          </button>
        )}
      </div>
      {!!status && <small role="status">{status}</small>}
      <div
        className="server-results"
        aria-label={tr("{title} servers", { title: kind === "subscription" ? tr("Subscription") : kind === "xray" ? "Xray" : "sing-box" })}
        role="group"
      >
        {awake.map(renderRow)}
        {!rows.length && <p>{tr("No matching servers")}</p>}
        {!!sleeping.length && (
          <details>
            <summary>
              {tr("Sleeping · {n} (unreachable, retrying with backoff)", { n: sleeping.length })}
            </summary>
            <button
              type="button"
              className="btn btn-quiet"
              disabled={busy || testing}
              onClick={() => void sweep("suspended")}
            >
              {tr("Test all sleeping")}
            </button>
            {sleeping.map(renderRow)}
          </details>
        )}
      </div>
      <small className="hint">
        {tr("Ping measures an HTTP round trip through the core. Latency includes TLS verification. A cheap reachability check runs first, so dead servers never start a core.")}
      </small>
    </>
  );
}

function formatBytes(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes, unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit += 1; }
  return `${value >= 100 || unit === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

function FeedCard({ feed, index, busy, run, setNotice }: {
  feed: Feed;
  index: number;
  busy: boolean;
  run: (action: string, value?: string, at?: number[]) => Promise<boolean>;
  setNotice: (text: string) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState("");
  const usage = usageSummary(feed.usage);
  const expiry = usage ? expiryState(usage.expire) : "none";
  const title = feed.title || (feed.remote
    ? tr("Subscription {n}", { n: index + 1 })
    : tr("Local import {n}", { n: index + 1 }));
  return (
    <article className="sub-card" data-expiry={expiry}>
      <div className="sub-card-head">
        <strong>{title}</strong>
        <span className="sub-count">{tr("{count} servers", { count: feed.names.length })}</span>
        {expiry === "expired" && <span className="sub-badge" data-tone="bad">{tr("Expired")}</span>}
        {expiry === "soon" && <span className="sub-badge" data-tone="warn">{tr("Expires soon")}</span>}
        {usage?.percent != null && usage.percent >= 90 && expiry !== "expired" &&
          <span className="sub-badge" data-tone="warn">{tr("Almost out of data")}</span>}
      </div>
      {usage && (
        <div className="sub-usage">
          {usage.percent != null && (
            <div className="sub-usage-bar" role="progressbar" aria-valuemin={0} aria-valuemax={100}
              aria-valuenow={usage.percent} aria-label={tr("Data used")}>
              <span data-high={usage.percent >= 90 || undefined} style={{ width: `${usage.percent}%` }} />
            </div>
          )}
          <p className="hint">
            {usage.percent != null ? (
              <>
                <span dir="ltr">{formatBytes(usage.used)} / {formatBytes(usage.total)}</span>
                {" "}{tr("used")} · <span dir="ltr">{formatBytes(usage.remaining ?? 0)}</span> {tr("left")}
              </>
            ) : (
              <>
                <span dir="ltr">{formatBytes(usage.used)}</span> {tr("used · unlimited")}
              </>
            )}
            {usage.expire > 0 && (
              <>
                {" · "}
                {expiry === "expired"
                  ? <>{tr("expired")} <span dir="ltr">{new Date(usage.expire * 1000).toLocaleDateString(language() === "fa" ? "fa-IR" : undefined)}</span></>
                  : <>{daysLeft(usage.expire)} {tr("days left")} · {tr("until")} <span dir="ltr">{new Date(usage.expire * 1000).toLocaleDateString(language() === "fa" ? "fa-IR" : undefined)}</span></>}
              </>
            )}
          </p>
        </div>
      )}
      <p className="hint">
        {feed.remote ? tr("Subscription") : tr("Local import")}
        {feed.updated_at ? " · " + tr("updated {ago}", { ago: agoText(feed.updated_at) }) : ""}
        {!!feed.skipped && " · " + tr("{n} unsupported entries skipped", { n: feed.skipped })}
      </p>
      {feed.cores && <div className="sub-summary">
        {["xray", "sing-box"].map(core => {
          const count = feed.cores?.filter(k => k === core).length;
          return count ? <small key={core}><RouteIcon name={core}/>{core === "xray" ? "Xray" : core} · {count}</small> : null;
        })}
      </div>}
      {editing ? (
        <div className="sub-rename">
          <input className="input" value={name} autoFocus maxLength={80}
            aria-label={tr("Subscription name")}
            onChange={e => setName(e.target.value)} />
          <button className="btn btn-primary" disabled={busy || !name.trim()}
            onClick={async () => {
              if (await run("rename", name.trim(), [index, 0])) setEditing(false);
            }}>{tr("Save name")}</button>
          <button className="btn btn-quiet" onClick={() => setEditing(false)}>{tr("Cancel")}</button>
        </div>
      ) : (
        <div className="sub-actions">
          {feed.remote && (
            <button className="btn btn-quiet" disabled={busy}
              onClick={async () => {
                if (await run("refresh", "", [index, 0]))
                  setNotice(tr("Subscription refreshed. Checking servers…"));
              }}>{tr("Refresh")}</button>
          )}
          <button className="btn btn-quiet" disabled={busy}
            onClick={() => { setName(feed.title ?? ""); setEditing(true); }}>
            {tr("Rename")}
          </button>
          {feed.web_page_url && (
            <button className="btn btn-quiet" disabled={busy}
              onClick={() => void native("open_page", { page: "subscription", body: feed.web_page_url }).catch(() => undefined)}>
              {tr("Provider page")}
            </button>
          )}
          <ConfirmAction label={tr("Remove list")} disabled={busy}
            message={tr("Remove this server list from this device?")}
            onConfirm={() => void run("remove", "", [index, 0])} />
        </div>
      )}
    </article>
  );
}

export function Servers({
  kind,
  changed,
}: {
  kind: string;
  changed: (available: boolean) => void;
}) {
  const [state, set] = useState<Catalog>(),
    [input, edit] = useState(""),
    [busy, wait] = useState(false),
    [error, fail] = useState("");
  const [preview, setPreview] = useState<{
    data: Preview;
    text: string;
    source: "clipboard" | "file";
  }>();
  const [manualOpen, setManualOpen] = useState(false);
  const [notice, setNotice] = useState("");
  const [clearOffer, setClearOffer] = useState(false);
  const title = kind === "subscription" ? tr("Subscription") : kind === "xray" ? "Xray" : "sing-box";
  useEffect(() => {
    let alive = true;
    library(kind)
      .then((c) => {
        if (alive) set(c);
      })
      .catch((e) => {
        if (alive) fail(String(e));
      });
    return () => {
      alive = false;
    };
  }, [kind]);
  async function run(action: string, value = "", at = [0, 0]) {
    wait(true);
    fail("");
    try {
      const c = await library(kind, action, value, at);
      set(c);
      if (action === "add") edit("");
      changed(c.feeds.length > 0);
      return true;
    } catch (e) {
      fail(String(e));
      return false;
    } finally {
      wait(false);
    }
  }
  // Parse in the backend without saving; only names and counts come back.
  async function startPreview(text: string, source: "clipboard" | "file") {
    fail("");
    setNotice("");
    setClearOffer(false);
    if (new Blob([text]).size > 2097152) return fail(tr("Input exceeds 2 MiB"));
    if (classifyInput(text) === "http")
      return fail(
        tr("HTTP subscription links are not accepted because they expose the subscription secret. Use the HTTPS link instead."),
      );
    wait(true);
    try {
      const data = await native<Preview>("server_library", {
        kind,
        action: "preview",
        input: text,
        at: [0, 0],
      });
      setPreview({ data, text, source });
    } catch (e) {
      fail(String(e));
      setManualOpen(true);
    } finally {
      wait(false);
    }
  }
  async function importFromClipboard() {
    let text: string;
    try {
      // Native clipboard everywhere in the app: Android through the
      // focus-guarded plugin, desktop through the Tauri clipboard
      // plugin. The webview clipboard is only a browser-dev fallback.
      text = (
        isTauri
          ? (await native<{ text: string }>("paste_subscription")).text
          : await navigator.clipboard.readText()
      ).trim();
    } catch {
      fail(tr("Clipboard unavailable. Use manual entry below."));
      setManualOpen(true);
      return;
    }
    if (!text) {
      fail(tr("Clipboard is empty. Copy a subscription link or server config first."));
      setManualOpen(true);
      return;
    }
    await startPreview(text, "clipboard");
  }
  async function confirmImport() {
    if (!preview) return;
    const { data, text, source } = preview;
    if (await run("add", text)) {
      setPreview(undefined);
      setNotice(
        data.skipped
          ? data.count === 1
            ? tr("Imported {n} server, {skipped} unsupported skipped. Checking them now…", { n: data.count, skipped: data.skipped })
            : tr("Imported {n} servers, {skipped} unsupported skipped. Checking them now…", { n: data.count, skipped: data.skipped })
          : data.count === 1
            ? tr("Imported {n} server. Checking them now…", { n: data.count })
            : tr("Imported {n} servers. Checking them now…", { n: data.count }),
      );
      if (source === "clipboard") setClearOffer(true);
    }
  }
  return (
    <div className="form-field services">
      <div className="sub-import">
      <h3><RouteIcon name={kind}/>{kind === "subscription" ? tr("Add subscription") : tr("{title} servers", { title })}</h3>
      <button
        type="button"
        className="btn btn-primary"
        disabled={busy}
        onClick={() => void importFromClipboard()}
      >
        {tr("Import from clipboard")}
      </button>
      <p className="hint">
        {tr("Copy an HTTPS subscription link or a server config, then tap once. You will see a short preview before anything is saved. Only import trusted sources; profiles and subscription URLs are stored locally.")}
      </p>
      {preview && (
        <div role="status">
          <p>
            <strong>
              {labelText(inputKindLabel(preview.data.kind, preview.data.count))} ·{" "}
              {preview.data.count === 1
                ? tr("{n} server", { n: preview.data.count })
                : tr("{n} servers", { n: preview.data.count })}
            </strong>
            {!!preview.data.cores.xray && <> · Xray {preview.data.cores.xray}</>}
            {!!preview.data.cores["sing-box"] && (
              <> · sing-box {preview.data.cores["sing-box"]}</>
            )}
            {!!preview.data.skipped && (
              <> · {tr("{n} unsupported skipped", { n: preview.data.skipped })}</>
            )}
          </p>
          <p className="hint">{preview.data.names.join(", ")}</p>
          {preview.data.duplicate != null ? (
            <>
              <p role="alert" className="field-error">
                {tr("Already imported. Use Refresh to update this subscription.")}
              </p>
              <div>
                {preview.data.remote && (
                  <button
                    className="btn btn-primary"
                    disabled={busy}
                    onClick={async () => {
                      if (await run("refresh", "", [preview.data.duplicate!, 0])) {
                        setPreview(undefined);
                        setNotice(tr("Subscription refreshed. Checking servers…"));
                      }
                    }}
                  >
                    {tr("Refresh it")}
                  </button>
                )}{" "}
                <button
                  className="btn btn-quiet"
                  disabled={busy}
                  onClick={() => setPreview(undefined)}
                >
                  {tr("Cancel")}
                </button>
              </div>
            </>
          ) : (
            <div>
              <button
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void confirmImport()}
              >
                {tr("Import")}
              </button>{" "}
              <button
                className="btn btn-quiet"
                disabled={busy}
                onClick={() => setPreview(undefined)}
              >
                {tr("Cancel")}
              </button>
            </div>
          )}
        </div>
      )}
      {!!notice && <p role="status">{notice}</p>}
      {clearOffer && (
        <p className="hint">
          {tr("The subscription secret is still in your clipboard.")}{" "}
          <button
            type="button"
            className="btn btn-quiet"
            onClick={async () => {
              try {
                if (isTauri && !/Android/i.test(navigator.userAgent)) {
                  await native("clear_clipboard");
                } else {
                  await navigator.clipboard.writeText("");
                }
                setClearOffer(false);
                setNotice(tr("Clipboard cleared."));
              } catch {
                fail(tr("Could not clear the clipboard here; clear it manually."));
              }
            }}
          >
            {tr("Clear clipboard")}
          </button>
        </p>
      )}
      <details
        open={manualOpen}
        onToggle={(e) => setManualOpen((e.target as HTMLDetailsElement).open)}
      >
        <summary>{tr("Enter manually or from file")}</summary>
        <textarea
          className="input mono"
          disabled={busy}
          rows={2}
          value={input}
          placeholder={tr("Share links, HTTPS subscription or outbound JSON")}
          aria-label={tr("{title} import", { title })}
          onChange={(e) => edit(e.target.value)}
          autoComplete="off"
          spellCheck={false}
        />
        <input
          type="file"
          aria-label={tr("Load {title} file", { title })}
          onChange={async (e) => {
            const f = e.target.files?.[0];
            e.target.value = "";
            if (!f) return;
            if (f.size > 2097152) return fail(tr("File exceeds 2 MiB"));
            try {
              await startPreview((await f.text()).trim(), "file");
            } catch {
              fail(tr("Cannot read file"));
            }
          }}
        />
        <button
          className="btn btn-primary"
          disabled={busy || !input.trim()}
          onClick={async () => {
            if (await run("add", input))
              setNotice(tr("Imported. Checking servers…"));
          }}
        >
          {kind === "subscription" ? tr("Add & use automatically") : tr("Import and select")}
        </button>
      </details>
      </div>
      {state && !state.feeds.length && (
        <div className="sub-empty">
          <strong>{tr("No subscriptions yet")}</strong>
          <p className="hint">{tr("Import a subscription link or server config above and its servers, data usage and expiry will appear here.")}</p>
        </div>
      )}
      {!!state?.feeds.length && <h3>{tr("My lists · {n}", { n: state.feeds.length })}</h3>}
      {!!state?.feeds.length && (
        <>
          <LiveServers
            key={state.revision}
            kind={kind}
            c={state}
            run={run}
            busy={busy}
          />
          {state.feeds.some(f => f.remote) && (
            <button className="btn btn-quiet" disabled={busy}
              onClick={async () => {
                if (await run("refresh_all"))
                  setNotice(tr("All subscriptions refreshed. Checking servers…"));
              }}>
              {tr("Refresh all subscriptions")}
            </button>
          )}
          {state.feeds.map((f, i) => (
            <FeedCard key={i} feed={f} index={i} busy={busy} run={run} setNotice={setNotice} />
          ))}
          {state.automatic !== true && (
            <label className="preference-check">
              <input
                type="checkbox"
                checked={state.fallback}
                disabled={busy}
                onChange={(e) => run("fallback", String(e.target.checked))}
              />{" "}
              {tr("Try up to three other servers from the same list if this one fails")}
            </label>
          )}
        </>
      )}
      {busy && <p role="status">{tr("Updating servers…")}</p>}
      {error && (
        <p role="alert" className="field-error">
          {error}
        </p>
      )}
    </div>
  );
}

import type { UiState } from "../types";
const open = (page: string, body = "") => native("open_page", { page, body });
function useRequest() {
  const [busy, wait] = useState(false),
    [error, fail] = useState("");
  async function run(task: () => Promise<unknown>) {
    wait(true);
    fail("");
    try {
      await task();
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  const notice = (
    <>
      {busy && <p role="status">{tr("Working…")}</p>}
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
    </>
  );
  return { run, busy, notice };
}
type ProtonServer = {
  index: number;
  manual_only: boolean;
  latency_ms: number | null;
  kbps: number | null;
  failures: number;
  measured_at: number | null;
  name: string;
  load?: number | null;
  country?: string;
  city?: string;
};
type Login = {
  guest?: boolean;
  signed_in?: boolean;
  installed?: string | null;
  code?: string;
  servers?: ProtonServer[];
  via?: string;
  refreshed_at?: number;
};
function protonMetrics(server: ProtonServer) {
  return [
    server.load != null ? tr("{load}% load", { load: server.load }) : tr("Load unknown"),
    server.manual_only && tr("Manual only"),
    server.latency_ms && tr("{n} ms", { n: server.latency_ms }),
    server.kbps && tr("{n} Mbps", { n: (server.kbps / 1000).toFixed(2) }),
    server.failures > 0 && tr("Recent failures"),
  ].filter(Boolean).join(" · ");
}

const serverFlag = (server?: ProtonServer) =>
  server?.country ? flag(server.country) + " " : "";
const proxyPreference = "duru-vpn.proton.proxy-only";
export function ProtonLogin({
  changed, connected,
}: {
  connected: boolean;
  changed: (ready: boolean, quick?: boolean) => void;
}) {
  const [proxyOnly, setProxyOnly] = useState(() => {
    try { return localStorage.getItem(proxyPreference) === "true"; }
    catch { return false; }
  });
  const [state, set] = useState<Login>({}),
    [index, select] = useState(-1),
    [query, filter] = useState("");
  const { run, busy, notice } = useRequest();
  useEffect(() => {
    let cancelled = false;
    void native<Login>("proton_account", { action: "status", index: 0 })
      .then(cached => {
        if (cancelled) return;
        set(cached);
        // Only refresh on opening the picker over an already connected route.
        if (connected && cached.signed_in && Date.now() / 1000 - (cached.refreshed_at ?? 0) >= 900) {
          void act("sync");
        }
      })
      .catch(() => undefined);
    return () => { cancelled = true; };
  }, []);
  const servers = state.servers ?? [];
  const reportedLoads = useMemo(
    () => state.servers?.filter(server => server.load != null).length ?? 0,
    [state.servers],
  );
  const highlighted = index < 0 ? servers.find(s => !s.manual_only) : servers[index];
  const installed = state.installed
    ? servers.find((server) => server.name === state.installed)
    : undefined;
  const installedLabel = installed?.name ?? state.installed ?? "";
  const needle = query.trim().toLowerCase();
  // Large directories should not rebuild thousands of option elements on
  // every background status tick.
  const options = useMemo(() => (state.servers ?? []).flatMap((server, position) => {
    if (needle && ![server.name, server.country, server.city]
        .some(value => value?.toLowerCase().includes(needle))) return [];
    return [(
      <option key={server.index} value={position}>
        {serverFlag(server)}{server.name} · {protonMetrics(server)}
        {server.city ? ` · ${server.city}` : ""}
      </option>
    )];
  }), [state.servers, needle]);
  const [refreshFailed, setRefreshFailed] = useState(false);
  const act = (action: string, chosen = index) =>
    run(async () => {
      const refreshing = ["sync", "poll", "guest", "auto"].includes(action);
      setRefreshFailed(false);
      const s = await native<Login>("proton_account", {
        action,
        index: action === "select" ? servers[chosen].index : 0,
        proxyOnly,
      }).catch(async (error) => {
        // Preserve the original error even if the cached status cannot be read.
        const cached = await native<Login>("proton_account", { action: "status", index: 0 })
          .catch(() => undefined);
        if (cached) set(cached);
        setRefreshFailed(refreshing && (action === "sync" || action === "poll" ||
          !cached || cached.refreshed_at === state.refreshed_at));
        select(-1);
        throw error;
      });
      set(s);
      select(-1);
      filter("");
      if (action === "guest") changed(true, true);
      if (action === "select" || action === "auto") changed(true);
      if (action === "logout") changed(false);
    });
  const choose = () => act(index < 0 ? "auto" : "select");
  return (
    <div className="form-field services">
      <h3>{tr("Proton VPN account")}</h3>
      <p className="hint">
        {tr("Experimental device sign-in. Approve only your own code at Proton. Your session is stored in an owner-only file on this device and stays signed in until you sign out. Selecting a server saves its WireGuard profile locally until it expires and backs up any manual profile.")}
      </p>
      <label className="preference-check">
        <input type="checkbox" checked={proxyOnly} disabled={busy}
          onChange={event => {
            const checked = event.target.checked;
            setProxyOnly(checked);
            try { localStorage.setItem(proxyPreference, String(checked)); }
            catch { /* The preference still applies for this session. */ }
          }} />
        {tr("Use proxy only for sign-in and server updates")}
      </label>
      <p className="hint">
        {tr("While connected, opening this list refreshes data older than 15 minutes through your current route. When disconnected, a temporary local proxy can start if direct access fails or proxy-only is checked.")}
      </p>
      {state.guest && <strong>{tr("Guest session")}</strong>}
      {!state.code && !state.signed_in && (
        <>
          <p className="hint">
            {tr("Guest access requires Proton approval. Duru VPN weighs load and previous connection reliability for eligible free servers and connects when all hops are ready. Place Proton first or immediately after Aether.")}
          </p>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => act("guest")}
          >
            {tr("Connect as guest")}
          </button>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => act("start")}
          >
            {tr("Get sign-in code")}
          </button>
        </>
      )}
      {state.code && (
        <>
          <strong>{tr("Device code")}</strong>
          <pre>{state.code}</pre>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => run(() => open("account"))}
          >
            {tr("Open Proton sign-in")}
          </button>
        </>
      )}
      {(state.code || state.signed_in || servers.length > 0) && (
        <button
          className="btn btn-quiet"
          disabled={busy}
          onClick={() => act("poll")}
        >
          {state.code ? tr("I approved the code") : tr("Refresh servers")}
        </button>
      )}
      {notice}
      {servers.length > 0 && !busy && (
        <div className="proton-rank" role="status">
          <strong>
            {refreshFailed || !state.refreshed_at
              ? tr("{n} servers · Saved list", { n: servers.length.toLocaleString() })
              : tr("{n} servers", { n: servers.length.toLocaleString() })}
          </strong>
          {!!state.refreshed_at && <small>
            {tr("Last updated {date}", { date: new Date(state.refreshed_at * 1000).toLocaleString() })}
          </small>}
          {state.via && <small>{tr("Last request via {via}", { via: state.via })}</small>}
          {reportedLoads < servers.length && <small>
            {reportedLoads === 0
              ? tr("Live load unavailable. You can still choose a server or use Automatic.")
              : tr("Load reported for {n} servers.", { n: reportedLoads.toLocaleString() })}
          </small>}
        </div>
      )}
      {installedLabel && (
        <div className="proton-config">
          <span className="proton-config-flag" aria-hidden="true">
            {installed?.country ? flag(installed.country) : "🌐"}
          </span>
          <div>
            <strong>{installedLabel}</strong>
            <small>
              {[
                installed?.city,
                installed && protonMetrics(installed),
                tr("WireGuard profile installed"),
              ]
                .filter(Boolean)
                .join(" · ")}
            </small>
          </div>
        </div>
      )}
      {servers.length > 0 && (
        <>
          <label className="field-label" htmlFor="proton-server">
            {tr("Proton VPN server")}
          </label>
          <input
            className="input"
            type="search"
            placeholder={tr("Filter by country, city or server name")}
            value={query}
            onChange={(e) => {
              filter(e.target.value);
              select(-1);
            }}
          />
          <select
            id="proton-server"
            disabled={busy}
            aria-label={tr("Proton VPN server")}
            className="input"
            value={index}
            onChange={(e) => select(Number(e.target.value))}
          >
            <option value={-1}>{tr("⚡ Automatic — best server")}</option>
            {options}
          </select>
          {options.length === 0 && <small>{tr("No matching servers.")}</small>}
          {highlighted && (
            <div className="proton-rank" aria-live="polite">
              <strong>{index < 0 ? tr("Recommended") : tr("Selected")} · {serverFlag(highlighted)}{highlighted.name}</strong>
              <small>{protonMetrics(highlighted)}</small>
              {!!highlighted.measured_at && <small>{tr("Measured {date}", { date: new Date(highlighted.measured_at * 1000).toLocaleString() })}</small>}
            </div>
          )}
          <p className="hint">
            {tr("Sorted by load, startup, speed and reliability. Only recently used tunnels show measured response time and a 32 KiB transfer estimate. Choose a server to pin it.")}
          </p>
          <button
            className="btn btn-primary"
            disabled={busy || !highlighted}
            onClick={choose}
          >
            {index < 0
              ? tr("Use best server automatically")
              : tr("Use {name}", { name: servers[index]?.name ?? tr("this server") })}
          </button>
        </>
      )}
      <button
        className="btn btn-quiet"
        disabled={busy}
        onClick={() => run(() => open("profiles"))}
      >
        {tr("Open Proton WireGuard downloads")}
      </button>
      <button
        className="btn btn-quiet"
        disabled={busy}
        onClick={() => act("logout")}
      >
        {tr("Sign out and remove session profile")}
      </button>
    </div>
  );
}

type FeedbackState = {
  enabled: boolean;
  preview: string;
  issue?: number;
  pending: boolean;
  failed: boolean;
};
const feedback = (action: string, token = "") =>
  native<FeedbackState>("feedback", { action, token });
export function useAutomaticFeedback(data: UiState | null) {
  const route = data?.settings.backend,
    chain = data?.settings.chain.join(","),
    transport = data?.settings.aether_protocol,
    winner = data?.snapshot?.auto_route;
  useEffect(() => {
    if (!isTauri || !route) return;
    const tick = () => {
      void feedback("tick").catch(() => undefined);
    };
    const start = window.setTimeout(tick, 1500),
      interval = window.setInterval(tick, 60000);
    window.addEventListener("duru-vpn-feedback", tick);
    return () => {
      clearTimeout(start);
      clearInterval(interval);
      window.removeEventListener("duru-vpn-feedback", tick);
    };
  }, [route, chain, transport, winner]);
}
function AutomaticFeedback() {
  const [state, set] = useState<FeedbackState>(),
    [token, edit] = useState(""),
    [consent, agree] = useState(false);
  const { run, busy, notice } = useRequest();
  useEffect(() => {
    let active = true;
    function refresh() {
      void feedback("status")
        .then((s) => {
          if (active) set(s);
        })
        .catch(() => undefined);
    }
    refresh();
    const interval = window.setInterval(refresh, 15000);
    return () => {
      active = false;
      clearInterval(interval);
    };
  }, []);
  return (
    <>
      <h2>{tr("Automatic feedback")}</h2>
      <p className="hint">
        {tr("When enabled, Duru VPN publishes diagnostics to one public issue in the Duru VPN repository under your GitHub account. Anyone can see your username, platform, version, selected protocols and recent error counts. Raw logs, server names and profiles stay on your device.")}
      </p>
      {state?.enabled ? (
        <>
          <strong>
            {state.issue ? tr("Enabled · GitHub #{issue}", { issue: state.issue }) : tr("Enabled")}
          </strong>
          <p role="status">
            {state.failed
              ? tr("Upload failed. Check your token and connection. Duru VPN will retry automatically.")
              : state.pending || !state.issue
                ? tr("Waiting for automatic upload.")
                : tr("Report up to date.")}
          </p>
          <button
            className="btn btn-quiet"
            disabled={busy}
            onClick={() =>
              run(async () => {
                set(await feedback("disable"));
                agree(false);
              })
            }
          >
            {tr("Disable and forget token")}
          </button>
          <small>
            {tr("Existing public reports remain on GitHub. Revoke the token in GitHub Settings.")}
          </small>
        </>
      ) : (
        <>
          <p className="hint">
            {tr("Use a dedicated, expiring GitHub token permitted to create and edit issues in this repository. Grant only Issues read and write if available. The token is stored unencrypted in an owner-only file on this device.")}
          </p>
          <button
            className="btn btn-quiet"
            onClick={() => run(() => open("tokens"))}
          >
            {tr("GitHub token settings")}
          </button>
          <input
            className="input"
            type="password"
            autoComplete="off"
            spellCheck={false}
            aria-label={tr("GitHub access token")}
            placeholder={tr("GitHub access token")}
            value={token}
            onChange={(e) => edit(e.target.value)}
          />
          <label className="preference-check">
            <input
              type="checkbox"
              checked={consent}
              onChange={(e) => agree(e.target.checked)}
            />{" "}
            {tr("I agree to publish these diagnostics automatically when I open Duru VPN, change routes or encounter errors.")}
          </label>
          <button
            className="btn btn-primary"
            disabled={busy || !consent || !token.trim()}
            onClick={() =>
              run(async () => {
                set(await feedback("enable", token));
                edit("");
                window.dispatchEvent(new Event("duru-vpn-feedback"));
              })
            }
          >
            {tr("Enable automatic feedback")}
          </button>
        </>
      )}
      {state?.preview && (
        <>
          <strong>{tr("Current snapshot")}</strong>
          <pre>{state.preview}</pre>
        </>
      )}
      <p className="hint">
        {tr("Up to eight recent snapshots are grouped together. Updates are limited to once every five minutes and duplicate snapshots are skipped.")}
      </p>
      {notice}
    </>
  );
}

export function Support({ panel, data }: { panel: number; data: UiState }) {
  const { run, busy, notice } = useRequest();
  const [result, show] = useState<{ route: string; codes: [string, number][] }>();
  const ready = data.snapshot?.state === "ready" && ["running", "external"].includes(data.engine);
  const route = [data.snapshot?.pid, data.snapshot?.started_at, data.snapshot?.auto_route, data.snapshot?.backend].join("/");
  const codes = ready && result?.route === route ? result.codes : undefined;
  return (
    <section className="card form-card services">
      {panel === 8 && <UpdateCenter data={data} />}
      {panel === 9 && <AutomaticFeedback />}
      {panel === 10 && (
        <>
          <h2>{tr("Service Access")}</h2>
          <p className="hint">
            {tr("Connect first. This checks signed-out web access through your current proxy for Google, Gemini, YouTube, ChatGPT and Claude. Your accounts and browser cookies are never used.")}
          </p>
          <button
            className="btn btn-primary"
            disabled={busy || !ready}
            onClick={() => run(async () => {
              show(undefined);
              show({ route, codes: await native<[string, number][]>("service_access") });
            })}
          >
            {busy ? tr("Testing…") : tr("Test current route")}
          </button>
          <div aria-live="polite">
            {codes?.map(([name, code]) => (
              <div className="access-result" key={name}>
                <strong><RouteIcon name={name}/>{name}</strong>
                <span data-ok={code >= 200 && code < 300}>
                  {code ? tr("HTTP {code}", { code }) : tr("No response")}
                </span>
              </div>
            ))}
          </div>
          {codes?.some(([, code]) => code === 403) && (
            <strong>
              {tr("This exit received a refusal. Select another eligible server in Connection Mode, reconnect and test again.")}
            </strong>
          )}
          <p className="hint">
            {tr("An HTTP 403 can come from shared exit IP reputation or region and account restrictions. Check service eligibility. A successful public page check does not guarantee account access.")}
          </p>
        </>
      )}
      {notice}
    </section>
  );
}
