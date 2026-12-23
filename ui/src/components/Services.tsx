import { RouteIcon } from "./RouteIcon";
import { ConfirmAction } from "./ui";
import { serverRows, type Sample, type Feed } from "../servers";
import { useEffect, useState, useMemo } from "react";
import { flag } from "../countries";
import { isTauri, native } from "../bridge";
import { UpdateCenter } from "./UpdateCenter";

export { native };
type Catalog = {
  feeds: Feed[];
  revision: number;
  automatic: boolean | null;
  samples: Sample[];
  active: [number, number];
  fallback: boolean;
};
export const proxyKinds = ["subscription", "xray", "sing-box"] as const;
export const library = (
  kind: string,
  action = "list",
  input = "",
  at = [0, 0],
) => native<Catalog>("server_library", { kind, action, input, at });

function LiveServers({
  kind,
  c,
  busy,
  run,
}: {
  kind: string;
  c: Catalog;
  busy: boolean;
  run: (action: string, value?: string, at?: number[]) => Promise<void>;
}) {
  const [list, setList] = useState(-1);
  const [sort, order] = useState("best"),
    [query, filter] = useState("");
  const [samples, update] = useState(
    () => new Map(c.samples.map((s) => [s.id.join(","), s])),
  );
  const [round, retest] = useState(0),
    [status, info] = useState("Checking…");
  const total = c.feeds.reduce((sum, f) => sum + f.names.length, 0);
  useEffect(() => {
    let stopped = false,
      offset = 0,
      timer: number;
    async function tick() {
      if (document.hidden) {
        timer = window.setTimeout(tick, 2000);
        return;
      }
      let delay = 30000;
      try {
        info(
          "Checking " +
            (offset + 1) +
            "–" +
            Math.min(offset + 3, total) +
            " of " +
            total,
        );
        const batch = await native<{ next: number; samples: Sample[] }>(
          "server_library",
          { kind, action: "probe", input: String(c.revision), at: [offset, 0] },
        );
        if (stopped) return;
        update((old) => {
          const next = new Map(old);
          for (const s of batch.samples) next.set(s.id.join(","), s);
          return next;
        });
        offset = batch.next;
        if (offset) delay = 200;
        else info("Checked " + total + " · repeats in 30s");
      } catch (e) {
        if (!stopped) info(String(e));
      }
      if (!stopped) timer = window.setTimeout(tick, delay);
    }
    void tick();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [kind, c.revision, total, round]);
  const rows = useMemo(
    () => serverRows(c.feeds, samples, query, sort, list),
    [c.feeds, samples, query, sort, list],
  );
  return (
    <>
      <label className="hint">
        Server choice
        <select
          className="input"
          disabled={busy}
          value={c.automatic == null ? "inherit" : String(c.automatic)}
          onChange={(e) => run("automatic", e.target.value)}
        >
          <option value="inherit">Follow connection mode</option>
          <option value="true">Automatic · fastest healthy</option>
          <option value="false">Manual · selected server</option>
        </select>
      </label>
      <p className="hint">
        Auto compares recent response times, variation and failures across lists.
        It checks a sample at startup when results are stale. Tap a row to pin it manually.
      </p>
      {c.feeds.length > 1 && <div className="sub-filters" role="group" aria-label="Filter by list">
        <button aria-pressed={list === -1} onClick={() => setList(-1)}>All · {total}</button>
        {c.feeds.map((feed, i) => <button key={i} aria-pressed={list === i}
          onClick={() => setList(i)}>List {i + 1} · {feed.names.length}</button>)}
      </div>}
      <input
        className="input"
        type="search"
        placeholder="Find a server or core"
        aria-label="Find a server"
        value={query}
        onChange={(e) => filter(e.target.value)}
      />
      <div className="server-sort">
        <select
          className="input"
          value={sort}
          aria-label="Sort servers"
          onChange={(e) => order(e.target.value)}
        >
          <option value="best">Best first</option>
          <option value="ping">Ping</option>
          <option value="latency">Latency</option>
          <option value="name">Name</option>
          <option value="original">Import order</option>
        </select>
        <button
          className="btn btn-quiet"
          disabled={busy || status.startsWith("Checking")}
          onClick={() => retest(round + 1)}
        >
          Test now
        </button>
      </div>
      <small>{status}</small>
      <div
        className="server-results"
        aria-label={kind + " servers"}
        role="group"
      >
        {rows.map(({ i, j, key, name, core, sample: s }) => {
          const active = c.automatic !== true && key === c.active.join(",");
          return (
            <button
              type="button"
              className="server-row"
              disabled={busy}
              aria-pressed={active}
              key={key}
              onClick={() => run("select", "", [i, j])}
            >
              <strong>{name}</strong>
              <small>
                {core && <><RouteIcon name={core}/>{core === "xray" ? "Xray" : "sing-box"} · </>}
                List {i + 1} · #{j + 1}
                {active ? " · Selected" : ""}
              </small>
              <span>
                {!s
                  ? "Pending"
                  : s.latency == null
                    ? "Unavailable"
                    : "Ping " + s.ping + " ms · Latency " + s.latency + " ms"}
              </span>
            </button>
          );
        })}
        {!rows.length && <p>No matching servers</p>}
      </div>
      <small className="hint">
        Ping measures an HTTP round trip through the core. Latency includes TLS
        verification. The list refreshes while visible.
      </small>
    </>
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
  const title = kind === "subscription" ? "Subscription" : kind === "xray" ? "Xray" : "sing-box";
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
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  return (
    <div className="form-field services">
      <div className="sub-import">
      <h3><RouteIcon name={kind}/>{kind === "subscription" ? "Add subscription" : title + " servers"}</h3>
      <button type="button" className="btn btn-quiet" disabled={busy} onClick={async () => {
        try {
          const value = isTauri && /Android/i.test(navigator.userAgent)
            ? (await native<{text:string}>("paste_subscription")).text
            : await navigator.clipboard.readText();
          const text = value.trim();
          if (!text) return fail("Clipboard is empty.");
          if (new Blob([text]).size > 2097152) return fail("Input exceeds 2 MiB");
          edit(text);
          fail("");
        } catch {
          fail("Clipboard unavailable. Paste into the field below.");
        }
      }}>Paste from clipboard</button>
      <textarea
        className="input mono"
        disabled={busy}
        rows={2}
        value={input}
        placeholder="Share links, HTTPS subscription or outbound JSON"
        aria-label={title + " import"}
        onChange={(e) => edit(e.target.value)}
        autoComplete="off"
        spellCheck={false}
      />
      <input
        type="file"
        aria-label={"Load " + title + " file"}
        onChange={async (e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (!f) return;
          if (f.size > 2097152) return fail("File exceeds 2 MiB");
          try {
            edit(await f.text());
          } catch {
            fail("Cannot read file");
          }
        }}
      />
      <p className="hint">
        Only import trusted sources. Profiles and subscription URLs are stored
        locally. Connections are checked through the tunnel using example.com.
      </p>
      <button
        className="btn btn-primary"
        disabled={busy || !input.trim()}
        onClick={() => run("add", input)}
      >
        {kind === "subscription" ? "Add & use automatically" : "Import and select"}
      </button>
      </div>
      {!!state?.feeds.length && <h3>My lists · {state.feeds.length}</h3>}
      {!!state?.feeds.length && (
        <>
          <LiveServers
            key={state.revision}
            kind={kind}
            c={state}
            run={run}
            busy={busy}
          />
          {state.feeds.map((f, i) => (
            <div className="service-list" key={i}>
              <strong>
                {f.remote ? "Subscription" : "Local import"} {i + 1} ·{" "}
                {f.names.length} servers
              </strong>
              {f.cores && <div className="sub-summary">
                {["xray", "sing-box"].map(core => {
                  const count = f.cores?.filter(k => k === core).length;
                  return count ? <small key={core}><RouteIcon name={core}/>{core === "xray" ? "Xray" : core} · {count}</small> : null;
                })}
              </div>}
              {!!f.skipped && (
                <p className="hint">{f.skipped} unsupported entries skipped</p>
              )}
              <div>
                {f.remote && (
                  <button
                    className="btn btn-quiet"
                    disabled={busy}
                    onClick={() => run("refresh", "", [i, 0])}
                  >
                    Refresh
                  </button>
                )}
                <ConfirmAction label="Remove list" disabled={busy}
                  message="Remove this server list from this device?"
                  onConfirm={() => void run("remove", "", [i, 0])} />
              </div>
            </div>
          ))}
          {state.automatic !== true && (
            <label className="preference-check">
              <input
                type="checkbox"
                checked={state.fallback}
                disabled={busy}
                onChange={(e) => run("fallback", String(e.target.checked))}
              />{" "}
              Try up to three other servers from the same list if this one fails
            </label>
          )}
        </>
      )}
      {busy && <p role="status">Updating servers…</p>}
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
      {busy && <p role="status">Working…</p>}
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
    server.load != null ? `${server.load}% load` : "Load unknown",
    server.manual_only && "Manual only",
    server.latency_ms && `${server.latency_ms} ms`,
    server.kbps && `${(server.kbps / 1000).toFixed(2)} Mbps`,
    server.failures > 0 && "Recent failures",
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
      <h3>Proton VPN account</h3>
      <p className="hint">
        Experimental device sign-in. Approve only your own code at Proton. Your
        session is stored in an owner-only file on this device and stays signed
        in until you sign out. Selecting a server saves its WireGuard profile
        locally until it expires and backs up any manual profile.
      </p>
      <label className="preference-check">
        <input type="checkbox" checked={proxyOnly} disabled={busy}
          onChange={event => {
            const checked = event.target.checked;
            setProxyOnly(checked);
            try { localStorage.setItem(proxyPreference, String(checked)); }
            catch { /* The preference still applies for this session. */ }
          }} />
        Use proxy only for sign-in and server updates
      </label>
      <p className="hint">
        While connected, opening this list refreshes data older than 15 minutes
        through your current route. When disconnected, a temporary local proxy
        can start if direct access fails or proxy-only is checked.
      </p>
      {state.guest && <strong>Guest session</strong>}
      {!state.code && !state.signed_in && (
        <>
          <p className="hint">
            Guest access requires Proton approval. Duru VPN weighs load and previous
            connection reliability for eligible free servers and connects when all hops are ready. Place
            Proton first or immediately after Aether.
          </p>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => act("guest")}
          >
            Connect as guest
          </button>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => act("start")}
          >
            Get sign-in code
          </button>
        </>
      )}
      {state.code && (
        <>
          <strong>Device code</strong>
          <pre>{state.code}</pre>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => run(() => open("account"))}
          >
            Open Proton sign-in
          </button>
        </>
      )}
      {(state.code || state.signed_in || servers.length > 0) && (
        <button
          className="btn btn-quiet"
          disabled={busy}
          onClick={() => act("poll")}
        >
          {state.code ? "I approved the code" : "Refresh servers"}
        </button>
      )}
      {notice}
      {servers.length > 0 && !busy && (
        <div className="proton-rank" role="status">
          <strong>
            {servers.length.toLocaleString()} servers
            {refreshFailed || !state.refreshed_at ? " · Saved list" : ""}
          </strong>
          {!!state.refreshed_at && <small>
            Last updated {new Date(state.refreshed_at * 1000).toLocaleString()}
          </small>}
          {state.via && <small>Last request via {state.via}</small>}
          {reportedLoads < servers.length && <small>
            {reportedLoads === 0
              ? "Live load unavailable. You can still choose a server or use Automatic."
              : `Load reported for ${reportedLoads.toLocaleString()} servers.`}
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
                "WireGuard profile installed",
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
            Proton VPN server
          </label>
          <input
            className="input"
            type="search"
            placeholder="Filter by country, city or server name"
            value={query}
            onChange={(e) => {
              filter(e.target.value);
              select(-1);
            }}
          />
          <select
            id="proton-server"
            disabled={busy}
            aria-label="Proton VPN server"
            className="input"
            value={index}
            onChange={(e) => select(Number(e.target.value))}
          >
            <option value={-1}>⚡ Automatic — best server</option>
            {options}
          </select>
          {options.length === 0 && <small>No matching servers.</small>}
          {highlighted && (
            <div className="proton-rank" aria-live="polite">
              <strong>{index < 0 ? "Recommended" : "Selected"} · {serverFlag(highlighted)}{highlighted.name}</strong>
              <small>{protonMetrics(highlighted)}</small>
              {!!highlighted.measured_at && <small>Measured {new Date(highlighted.measured_at * 1000).toLocaleString()}</small>}
            </div>
          )}
          <p className="hint">
            Sorted by load, startup, speed and reliability. Only recently used
            tunnels show measured response time and a 32 KiB transfer estimate.
            Choose a server to pin it.
          </p>
          <button
            className="btn btn-primary"
            disabled={busy || !highlighted}
            onClick={choose}
          >
            {index < 0
              ? "Use best server automatically"
              : `Use ${servers[index]?.name ?? "this server"}`}
          </button>
        </>
      )}
      <button
        className="btn btn-quiet"
        disabled={busy}
        onClick={() => run(() => open("profiles"))}
      >
        Open Proton WireGuard downloads
      </button>
      <button
        className="btn btn-quiet"
        disabled={busy}
        onClick={() => act("logout")}
      >
        Sign out and remove session profile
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
      <h2>Automatic feedback</h2>
      <p className="hint">
        When enabled, Duru VPN publishes diagnostics to one public issue in
        the Duru VPN repository under your GitHub account. Anyone can see your
        username, platform, version, selected protocols and recent error counts.
        Raw logs, server names and profiles stay on your device.
      </p>
      {state?.enabled ? (
        <>
          <strong>
            Enabled {state.issue ? "· GitHub #" + state.issue : ""}
          </strong>
          <p role="status">
            {state.failed
              ? "Upload failed. Check your token and connection. Duru VPN will retry automatically."
              : state.pending || !state.issue
                ? "Waiting for automatic upload."
                : "Report up to date."}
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
            Disable and forget token
          </button>
          <small>
            Existing public reports remain on GitHub. Revoke the token in GitHub
            Settings.
          </small>
        </>
      ) : (
        <>
          <p className="hint">
            Use a dedicated, expiring GitHub token permitted to create and edit
            issues in this repository. Grant only Issues read and write if
            available. The token is stored unencrypted in an owner-only file on
            this device.
          </p>
          <button
            className="btn btn-quiet"
            onClick={() => run(() => open("tokens"))}
          >
            GitHub token settings
          </button>
          <input
            className="input"
            type="password"
            autoComplete="off"
            spellCheck={false}
            aria-label="GitHub access token"
            placeholder="GitHub access token"
            value={token}
            onChange={(e) => edit(e.target.value)}
          />
          <label className="preference-check">
            <input
              type="checkbox"
              checked={consent}
              onChange={(e) => agree(e.target.checked)}
            />{" "}
            I agree to publish these diagnostics automatically when I open
            Duru VPN, change routes or encounter errors.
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
            Enable automatic feedback
          </button>
        </>
      )}
      {state?.preview && (
        <>
          <strong>Current snapshot</strong>
          <pre>{state.preview}</pre>
        </>
      )}
      <p className="hint">
        Up to eight recent snapshots are grouped together. Updates are limited
        to once every five minutes and duplicate snapshots are skipped.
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
          <h2>Service Access</h2>
          <p className="hint">
            Connect first. This checks signed-out web access through your
            current proxy for Google, Gemini, YouTube, ChatGPT and Claude. Your accounts and browser cookies are never
            used.
          </p>
          <button
            className="btn btn-primary"
            disabled={busy || !ready}
            onClick={() => run(async () => {
              show(undefined);
              show({ route, codes: await native<[string, number][]>("service_access") });
            })}
          >
            {busy ? "Testing…" : "Test current route"}
          </button>
          <div aria-live="polite">
            {codes?.map(([name, code]) => (
              <div className="access-result" key={name}>
                <strong><RouteIcon name={name}/>{name}</strong>
                <span data-ok={code >= 200 && code < 300}>
                  {code ? "HTTP " + code : "No response"}
                </span>
              </div>
            ))}
          </div>
          {codes?.some(([, code]) => code === 403) && (
            <strong>
              This exit received a refusal. Select another eligible server in
              Connection Mode, reconnect and test again.
            </strong>
          )}
          <p className="hint">
            An HTTP 403 can come from shared exit IP reputation or region and
            account restrictions. Check service eligibility. A successful public
            page check does not guarantee account access.
          </p>
        </>
      )}
      {notice}
    </section>
  );
}
