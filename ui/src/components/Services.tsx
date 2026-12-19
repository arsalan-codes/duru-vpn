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
