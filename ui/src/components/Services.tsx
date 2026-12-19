import { serverRows, type Sample, type Feed } from "../servers";
import { useEffect, useState, useMemo } from "react";
import { isTauri } from "../bridge";

export async function native<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  if (!isTauri)
    throw Error("Open Torbor on Android or Linux to use this feature.");
  return (await import("@tauri-apps/api/core")).invoke<T>(command, args);
}
type Catalog = {
  feeds: Feed[];
  revision: number;
  automatic: boolean | null;
  samples: Sample[];
  active: [number, number];
  fallback: boolean;
};
export const proxyKinds = ["xray", "sing-box"] as const;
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
    () => serverRows(c.feeds, samples, query, sort),
    [c.feeds, samples, query, sort],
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
        Auto ranks recent tunnel checks across every list. With no results it
        tests a short batch first. Tap a row to pin it manually.
      </p>
      <input
        className="input"
        type="search"
        placeholder="Find a server"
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
        {rows.map(({ i, j, key, name, sample: s }) => {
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
  const title = kind === "xray" ? "Xray" : "sing-box";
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
      <h3>{title} servers</h3>
      <textarea
        className="input mono"
        rows={3}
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
        Import and select
      </button>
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
                <button
                  className="btn btn-quiet"
                  disabled={busy}
                  onClick={() => {
                    if (
                      window.confirm(
                        "Remove this server list from this device?",
                      )
                    )
                      void run("remove", "", [i, 0]);
                  }}
                >
                  Remove list
                </button>
              </div>
            </div>
          ))}
          {state.automatic !== true && (
            <label>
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
type Login = {
  guest?: boolean;
  installed?: string;
  code?: string;
  servers?: string[];
};
export function ProtonLogin({
  changed,
}: {
  changed: (ready: boolean, quick?: boolean) => void;
}) {
  const [state, set] = useState<Login>({}),
    [index, select] = useState(-1),
    [query, filter] = useState(""),
    [selected, show] = useState("");
  const { run, busy, notice } = useRequest();
  useEffect(() => {
    void native<Login>("proton_account", { action: "status", index: 0 })
      .then(set)
      .catch(() => undefined);
  }, []);
  const act = (action: string) =>
    run(async () => {
      const s = await native<Login>("proton_account", {
        action,
        index: Math.max(index, 0),
      }).catch(async (error) => {
        set(
          await native<Login>("proton_account", { action: "status", index: 0 }),
        );
        throw error;
      });
      set(s);
      select(-1);
      filter("");
      if (action === "guest") {
        show(s.installed ?? "");
        changed(true, true);
      }
      if (action === "select") {
        show(s.servers?.[index] ?? "");
        changed(true);
      }
      if (action === "logout") {
        show("");
        changed(false);
      }
    });
  return (
    <div className="form-field services">
      <h3>Proton VPN account</h3>
      <p className="hint">
        Experimental device sign-in. Approve only your own code at Proton. Your
        session token stays in memory. Selecting a server saves its WireGuard
        profile locally until it expires and backs up any manual profile.
      </p>
      {state.guest && (
        <strong>Guest session · {state.installed || "Choose a server"}</strong>
      )}
      {!state.code && !state.servers && (
        <>
          <p className="hint">
            Guest access requires Proton approval. Torbor picks the least loaded
            eligible free server and connects when all hops are ready. Place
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
      {(state.code || state.servers) && (
        <button
          className="btn btn-quiet"
          disabled={busy}
          onClick={() => act("poll")}
        >
          {state.code ? "I approved the code" : "Refresh servers"}
        </button>
      )}
      {state.servers && state.servers.length > 0 && (
        <>
          <input
            className="input"
            type="search"
            placeholder="Country or server name"
            value={query}
            onChange={(e) => {
              filter(e.target.value);
              select(-1);
            }}
          />
          <select
            aria-label="Proton VPN server"
            className="input"
            value={index}
            onChange={(e) => select(Number(e.target.value))}
          >
            <option value={-1} disabled>
              Choose a server by load
            </option>
            {state.servers.map(
              (s, i) =>
                s.toLowerCase().includes(query.toLowerCase()) && (
                  <option key={i} value={i}>
                    {s}
                  </option>
                ),
            )}
          </select>
          <button
            className="btn btn-primary"
            disabled={busy || index < 0}
            onClick={() => act("select")}
          >
            Use this server
          </button>
        </>
      )}
      {selected && <p>Installed {selected}</p>}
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
      {notice}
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
    window.addEventListener("torbor-feedback", tick);
    return () => {
      clearTimeout(start);
      clearInterval(interval);
      window.removeEventListener("torbor-feedback", tick);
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
        When enabled, Torbor publishes diagnostics to one public issue in
        arsalan-codes/torbor under your GitHub account. Anyone can see your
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
              ? "Upload failed. Check your token and connection. Torbor will retry automatically."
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
          <label>
            <input
              type="checkbox"
              checked={consent}
              onChange={(e) => agree(e.target.checked)}
            />{" "}
            I agree to publish these diagnostics automatically when I open
            Torbor, change routes or encounter errors.
          </label>
          <button
            className="btn btn-primary"
            disabled={busy || !consent || !token.trim()}
            onClick={() =>
              run(async () => {
                set(await feedback("enable", token));
                edit("");
                window.dispatchEvent(new Event("torbor-feedback"));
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
  const [release, set] = useState<{
      tag: string;
      available: boolean;
      file: string;
    }>(),
    [done, finish] = useState(false),
    [codes, show] = useState<number[]>();
  return (
    <section className="card form-card services">
      {panel === 8 && (
        <>
          <h2>Torbor {data.version}</h2>
          <p className="hint">
            Check the latest stable release on GitHub. Torbor verifies the
            download against the release checksum and GitHub digest before
            opening the system installer.
          </p>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() =>
              run(async () => {
                finish(false);
                set(await native("check_update"));
              })
            }
          >
            Check for updates
          </button>
          {release && (
            <p>
              {release.available ? "Update available" : "Up to date"} ·{" "}
              {release.tag}
            </p>
          )}
          {release?.available && (
            <>
              <p>{release.file}</p>
              <p className="hint">
                Disconnect before installing.{" "}
                {data.mobile
                  ? "Android will ask you to approve the APK."
                  : "Requires Arch Linux, polkit and administrator approval."}
              </p>
              <button
                className="btn btn-primary"
                disabled={busy}
                onClick={() =>
                  run(async () => {
                    await native("install_update", { tag: release.tag });
                    finish(true);
                  })
                }
              >
                Download and install
              </button>
            </>
          )}
          {done && (
            <p>
              {data.mobile
                ? "Follow the Android installer."
                : "Installed. Restart Torbor."}
            </p>
          )}
          <button
            className="btn btn-quiet"
            onClick={() => run(() => open("release"))}
          >
            View release notes
          </button>
        </>
      )}
      {panel === 9 && <AutomaticFeedback />}
      {panel === 10 && (
        <>
          <h2>Google and Gemini</h2>
          <p className="hint">
            Connect first. This checks signed-out web access through your
            current proxy. Your Google account and browser cookies are never
            used.
          </p>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => run(async () => show(await native("google_check")))}
          >
            Test current route
          </button>
          {codes?.map((code, i) => (
            <p key={i}>
              {i ? "Gemini" : "Google"} ·{" "}
              {code ? "HTTP " + code : "No response"}
            </p>
          ))}
          {codes?.includes(403) && (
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
