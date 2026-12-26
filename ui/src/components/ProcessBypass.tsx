import { useEffect, useMemo, useState } from "react";
import { backend } from "../bridge";
import { Icon } from "../icons";
import {
  addProcess,
  normalizeProcessName,
  normalizeProcesses,
  removeProcess,
  validProcessName,
} from "../platform";
import type { Platform } from "../types";
import { tr } from "../i18n";

/**
 * Desktop per-process bypass editor bound to tun.bypass_processes.
 * Running processes come from list_installed_apps (tasklist / ps); a name
 * can always be typed manually for apps that are not running yet.
 */
export function ProcessBypassPanel({
  processes,
  platform,
  onProcesses,
}: {
  processes: string[];
  platform: Platform;
  onProcesses: (processes: string[]) => void;
}) {
  const selected = useMemo(() => normalizeProcesses(processes), [processes]);
  const selectedKeys = useMemo(
    () => new Set(selected.map((name) => name.toLowerCase())),
    [selected],
  );
  const [running, setRunning] = useState<string[] | null>(null);
  const [loadError, setLoadError] = useState("");
  const [query, setQuery] = useState("");
  const [manual, setManual] = useState("");
  const [manualError, setManualError] = useState("");

  useEffect(() => {
    let alive = true;
    backend
      .installedApps()
      .then((response) => {
        if (!alive) return;
        setRunning(
          normalizeProcesses((response.apps ?? []).map((app) => app.package)),
        );
      })
      .catch((error) => {
        if (alive) {
          setRunning([]);
          setLoadError(
            error instanceof Error ? error.message : String(error),
          );
        }
      });
    return () => {
      alive = false;
    };
  }, []);

  const needle = query.trim().toLowerCase();
  const visible = (running ?? []).filter(
    (name) => !needle || name.toLowerCase().includes(needle),
  );

  function addManual() {
    const name = normalizeProcessName(manual);
    if (!validProcessName(name)) {
      setManualError(
        platform === "windows"
          ? tr("Enter a process name such as firefox.exe (no path, no spaces).")
          : tr("Enter a process name such as firefox (no path, no spaces)."),
      );
      return;
    }
    if (selectedKeys.has(name.toLowerCase())) {
      setManualError(tr("That process is already bypassed."));
      return;
    }
    onProcesses(addProcess(selected, name));
    setManual("");
    setManualError("");
  }

  return (
    <section className="card form-card bypass-card" aria-label={tr("Process bypass")}>
      <div className="card-head">
        <div>
          <h2>{tr("Process Bypass")}</h2>
          <p>
            {platform === "windows"
              ? tr("These processes connect directly, outside the Windows System Tunnel.")
              : tr("Saved for the Windows System Tunnel and future Linux support; it does not change Linux routing yet.")}
          </p>
        </div>
        <span className="card-icon">
          <Icon name="route" size={17} />
        </span>
      </div>

      {selected.length > 0 && (
        <div className="form-field">
          <span className="field-label">{tr("Bypassed processes ({n})", { n: selected.length })}</span>
          {selected.map((name) => (
            <div className="line" key={name.toLowerCase()}>
              <span className="mono">{name}</span>
              <button
                type="button"
                className="btn btn-quiet btn-sm"
                aria-label={tr("Remove {name} from process bypass", { name })}
                onClick={() => onProcesses(removeProcess(selected, name))}
              >
                {tr("Remove")}
              </button>
            </div>
          ))}
        </div>
      )}

      <div className="form-field">
        <label htmlFor="bypass-process-manual" className="field-label">
          {tr("Add a process by name")}
        </label>
        <div className="line">
          <input
            id="bypass-process-manual"
            className="input mono"
            dir="ltr"
            spellCheck={false}
            autoComplete="off"
            placeholder={platform === "windows" ? "firefox.exe" : "firefox"}
            value={manual}
            onChange={(event) => {
              setManual(event.target.value);
              setManualError("");
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                addManual();
              }
            }}
          />
          <button type="button" className="btn btn-quiet" onClick={addManual}>
            {tr("Add")}
          </button>
        </div>
        {manualError && (
          <p className="field-error" role="alert">{manualError}</p>
        )}
        <p className="hint">
          {platform === "windows"
            ? tr("Matching is by process name including .exe. Applies when System Tunnel is enabled; reconnect after changing it.")
            : tr("Matching is by process name. Applies when System Tunnel is enabled; reconnect after changing it.")}
        </p>
      </div>

      <div className="form-field">
        <label htmlFor="bypass-process-search" className="field-label">
          {tr("Running processes")}
        </label>
        <input
          id="bypass-process-search"
          className="input"
          type="search"
          placeholder={tr("Search running processes")}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        {running === null ? (
          <p className="hint">{tr("Loading running processes…")}</p>
        ) : loadError ? (
          <p className="hint">{tr("Could not list running processes ({error}). Add a name manually above.", { error: loadError })}</p>
        ) : visible.length === 0 ? (
          <p className="hint">{tr("No running processes match.")}</p>
        ) : (
          visible.slice(0, 80).map((name) => {
            const checked = selectedKeys.has(name.toLowerCase());
            return (
              <label className="line" key={name.toLowerCase()}>
                <span className="mono">{name}</span>
                <input
                  type="checkbox"
                  checked={checked}
                  aria-label={tr("Bypass {name}", { name })}
                  onChange={() =>
                    onProcesses(
                      checked
                        ? removeProcess(selected, name)
                        : addProcess(selected, name),
                    )
                  }
                />
              </label>
            );
          })
        )}
        {visible.length > 80 && (
          <p className="hint">{tr("Showing the first 80 matches; search to narrow the list.")}</p>
        )}
      </div>
    </section>
  );
}
