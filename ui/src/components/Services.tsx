import { useEffect, useState } from "react";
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
  feeds: { names: string[]; skipped: number; remote: boolean }[];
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

export function Servers({
  kind,
  changed,
}: {
  kind: string;
  changed: (available: boolean) => void;
}) {
  const [state, set] = useState<Catalog>(),
    [input, edit] = useState(""),
    [query, filter] = useState(""),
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
      filter("");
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
          <input
            className="input"
            type="search"
            placeholder="Find a server"
            value={query}
            onChange={(e) => filter(e.target.value)}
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
              <select
                className="input"
                aria-label={title + " servers " + (i + 1)}
                disabled={busy}
                value={i === state.active[0] ? state.active[1] : -1}
                onChange={(e) => run("select", "", [i, Number(e.target.value)])}
              >
                <option disabled value={-1}>
                  Select a server
                </option>
                {f.names.map((name, j) =>
                  name.toLowerCase().includes(query.toLowerCase()) ||
                  (i === state.active[0] && j === state.active[1]) ? (
                    <option key={j} value={j}>
                      {name}
                    </option>
                  ) : null,
                )}
              </select>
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
          <label>
            <input
              type="checkbox"
              checked={state.fallback}
              disabled={busy}
              onChange={(e) => run("fallback", String(e.target.checked))}
            />{" "}
            Try up to three other servers from the same list if this one fails
          </label>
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
type Login = { guest?: boolean; installed?: string; code?: string; servers?: string[] };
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
      }).catch(async error=>{
        set(await native<Login>("proton_account",{action:"status",index:0}));
        throw error;
      });
      set(s);
      select(-1);
      filter("");
      if (action === "guest") {
        show(s.installed ?? "");
        changed(true,true);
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
      {state.guest && <strong>Guest session · {state.installed || "Choose a server"}</strong>}
      {!state.code && !state.servers && (
        <>
        <p className="hint">Guest access requires Proton approval. Torbor picks the least loaded eligible free server and connects when all hops are ready. Place Proton first or immediately after Aether.</p>
        <button className="btn btn-primary" disabled={busy} onClick={()=>act("guest")}>Connect as guest</button>
        <button
          className="btn btn-primary"
          disabled={busy}
          onClick={() => act("start")}
        >
          Get sign-in code
        </button></>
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

export function Support({ panel, data }: { panel: number; data: UiState }) {
  const { run, busy, notice } = useRequest();
  const [release, set] = useState<{
      tag: string;
      available: boolean;
      file: string;
    }>(),
    [done, finish] = useState(false),
    [notes, edit] = useState(""),
    [codes, show] = useState<number[]>();
  const events = [data.error ?? "", ...data.logs];
  const categories: [string, RegExp][] = [
    ["Timeout", /timeout|timed out/i],
    ["DNS", /dns.*(fail|error)|resolve.*fail/i],
    ["Connection refused", /refused/i],
    ["Permission", /denied|cap_net_admin/i],
    ["Network", /unreachable|reset by peer|network is down/i],
    ["HTTP 403", /403|forbidden/i],
    ["Engine", /panic|unexpectedly|stopped during/i],
  ];
  const report = [
    "Torbor " + data.version,
    "Platform " + (data.mobile ? "Android" : "Linux"),
    "Engine " + data.settings.backend,
    "Recent event counts",
    ...categories.map(
      ([label, pattern]) =>
        label + " " + events.filter((l) => pattern.test(l)).length,
    ),
    "",
    notes.trim(),
  ].join("\n");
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
      {panel === 9 && (
        <>
          <h2>Report a problem</h2>
          <p className="hint">
            This summary counts matching log lines on this device. No raw logs,
            server names or profiles are included. Keep keys, addresses and
            account details out of your notes.
          </p>
          <textarea
            className="input"
            maxLength={900}
            rows={4}
            placeholder="What happened? What did you expect?"
            value={notes}
            onChange={(e) => edit(e.target.value)}
          />
          <strong>Report preview</strong>
          <pre>{report}</pre>
          <p className="hint">
            Opening a draft sends this preview to GitHub in the browser URL. It
            becomes public when you submit the issue on GitHub.
          </p>
          <button
            className="btn btn-primary"
            disabled={busy}
            onClick={() => run(() => open("feedback", report))}
          >
            Open draft on GitHub
          </button>
        </>
      )}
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
