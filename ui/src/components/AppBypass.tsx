import { useCallback, useEffect, useMemo, useState } from "react";
import {
  MAX_BYPASS_APPS,
  appGroups,
  filterInstalledApps,
  normalizePackages,
  sortInstalledApps,
  validPackageName,
} from "../apps";
import { readPreference, savePreference } from "../privacy";
import { backend, native } from "../bridge";
import { Icon } from "../icons";
import type { AppBypassMode, InstalledApp } from "../types";
import { tr } from "../i18n";
import { Badge, Segmented, Spinner, Switch } from "./ui";

let catalogCache: InstalledApp[] | null = null;

interface RowApp extends InstalledApp {
  missing?: boolean;
}

function AppRow({
  app,
  checked,
  onToggle,
}: {
  app: RowApp;
  checked: boolean;
  onToggle: () => void;
}) {
  const initial = app.label.trim().slice(0, 1).toUpperCase() || "?";
  return (
    <label
      className="app-row"
      data-selected={checked || undefined}
      data-missing={app.missing || undefined}
    >
      <input
        type="checkbox"
        className="app-row-input"
        checked={checked}
        onChange={onToggle}
      />
      {app.icon ? (
        <img
          className="app-icon"
          src={app.icon}
          alt=""
          loading="lazy"
          draggable={false}
        />
      ) : (
        <span className="app-icon app-icon-fallback" aria-hidden="true">
          {initial}
        </span>
      )}
      <span className="app-copy">
        <strong>{app.label}</strong>
        <small>{app.package}</small>
      </span>
      {app.missing ? (
        <Badge tone="warn">{tr("Not installed")}</Badge>
      ) : app.system ? (
        <span className="app-badge-system">{tr("System")}</span>
      ) : null}
      <span className="app-check" aria-hidden="true">
        <Icon name="check" size={13} />
      </span>
    </label>
  );
}

export function AppBypassPanel({
  apps,
  mode,
  onApps,
  onMode,
}: {
  apps: string[];
  mode: AppBypassMode;
  onApps: (apps: string[]) => void;
  onMode: (mode: AppBypassMode) => void;
}) {
  const selectedSet = useMemo(() => new Set(apps), [apps]);
  const [catalog, setCatalog] = useState<InstalledApp[] | null>(catalogCache);
  const [loading, setLoading] = useState(catalogCache === null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "selected">("all");
  const [showSystem, setShowSystem] = useState(false);
  const [suggestions, setSuggestions] = useState(() => readPreference("suggestions"));
  const [usage, setUsage] = useState<{granted: boolean; recent?: string[]} | null>(null);
  const [usageError, setUsageError] = useState("");
  useEffect(() => {
    if (!suggestions || mode !== "exclude") {
      setUsage(null);
      setUsageError("");
      return;
    }
    let revision = 0;
    async function refresh() {
      if (document.hidden) return;
      const id = ++revision;
      try {
        const result = await native<{granted: boolean; recent?: string[]}>("vpn_privacy", {action: "suggestions"});
        if (id === revision) { setUsage(result); setUsageError(""); }
      } catch {
        if (id === revision) { setUsage(null); setUsageError(tr("Unable to read usage statistics.")); }
      }
    }
    void refresh();
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      revision++;
      document.removeEventListener("visibilitychange", refresh);
      window.removeEventListener("focus", refresh);
    };
  }, [suggestions, mode]);
  const [manual, setManual] = useState("");
  const [manualError, setManualError] = useState<string | null>(null);

  const load = useCallback(async (force = false) => {
    if (!force && catalogCache) {
      setCatalog(catalogCache);
      setLoading(false);
      setError(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const response = await backend.installedApps();
      const seen = new Set<string>();
      const list = sortInstalledApps(
        (response.apps ?? [])
          .filter((app) => {
            if (!app.package || seen.has(app.package)) return false;
            seen.add(app.package);
            return true;
          })
          .map((app) => ({
            ...app,
            label: app.label?.trim() || app.package,
            icon: app.icon || "",
            system: Boolean(app.system),
          })),
      );
      catalogCache = list;
      setCatalog(list);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const catalogMap = useMemo(
    () => new Map((catalog ?? []).map((app) => [app.package, app])),
    [catalog],
  );
  const visible = useMemo(
    () =>
      filterInstalledApps(
        catalog ?? [],
        query,
        true,
        filter === "selected" ? selectedSet : null,
      ).filter(app => !app.system || showSystem || !!query.trim() || selectedSet.has(app.package)),
    [catalog, query, showSystem, filter, selectedSet],
  );
  const missing = useMemo(() => {
    if (!catalog) return [] as string[];
    const needle = query.trim().toLowerCase();
    return apps
      .filter((pkg) => !catalogMap.has(pkg))
      .filter(
        (pkg) =>
          !needle ||
          pkg.toLowerCase().includes(needle),
      );
  }, [apps, catalog, catalogMap, query, filter]);

  const { chosen, suggested, others } = useMemo(() => appGroups(
    visible, selectedSet, mode === "exclude" && suggestions && usage?.granted ? usage.recent ?? [] : [],
  ), [visible, selectedSet, mode, suggestions, usage]);
  const atLimit = apps.length >= MAX_BYPASS_APPS;
  const canSelectVisible =
    !atLimit && visible.some((app) => !selectedSet.has(app.package));

  function toggle(pkg: string) {
    if (selectedSet.has(pkg)) {
      onApps(normalizePackages(apps.filter((value) => value !== pkg)));
    } else if (!atLimit) {
      onApps(normalizePackages([...apps, pkg]));
    }
  }

  function selectVisible() {
    const additions = visible
      .map((app) => app.package)
      .filter((pkg) => !selectedSet.has(pkg));
    onApps(
      normalizePackages([...apps, ...additions]).slice(0, MAX_BYPASS_APPS),
    );
  }

  function addManual() {
    const value = manual.trim();
    if (!validPackageName(value)) {
      setManualError(
        tr("Enter a valid Android package ID such as com.example.app."),
      );
      return;
    }
    if (selectedSet.has(value)) {
      setManualError(tr("That package is already selected."));
      return;
    }
    if (atLimit) {
      setManualError(tr("You can select up to {n} apps.", { n: MAX_BYPASS_APPS }));
      return;
    }
    onApps(normalizePackages([...apps, value]));
    setManual("");
    setManualError(null);
  }

  const labelFor = (pkg: string) => catalogMap.get(pkg)?.label ?? pkg;
  const rowCount = missing.length + visible.length;

  return (
    <section className="card form-card app-bypass-card" aria-label={tr("App Bypass")}>
      <div className="app-bypass-toolbar">
        <div className="app-search">
          <Icon name="search" size={15} />
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={tr("Search apps or package IDs")}
            aria-label={tr("Search apps or package IDs")}
            spellCheck={false}
            autoComplete="off"
          />
          {query && (
            <button
              type="button"
              className="app-search-clear"
              aria-label={tr("Clear search")}
              onClick={() => setQuery("")}
            >
              <Icon name="x" size={12} />
            </button>
          )}
        </div>
        <button
          type="button"
          className="icon-btn app-refresh"
          aria-label={tr("Refresh installed apps")}
          title={tr("Refresh installed apps")}
          disabled={loading}
          onClick={() => void load(true)}
        >
          {loading ? <Spinner size={15} /> : <Icon name="refresh" size={16} />}
        </button>
      </div>

      {mode === "exclude" && <>
        <div className="line usage-permission">
          <div>{tr("Bypass Suggestions")}</div>
          <Switch label={tr("Bypass Suggestions")} checked={suggestions} onChange={value => {
            savePreference("suggestions", value);
            setSuggestions(value);
          }}/>
        </div>
        <p className="hint">{tr("Based on seven days of local app usage. Only apps you select are excluded.")}</p>
        {suggestions && usage?.granted === false &&
          <button className="line privacy-link" onClick={() => {
            void native("vpn_privacy", {action: "usage"}).catch(err => setUsageError(String(err)));
          }}>{tr("Allow usage access for Duru VPN")} <Icon name="chevronRight" size={16}/></button>}
        {usageError && <p role="status" className="field-error">{usageError}</p>}
      </>}
      {mode === "only" && <p className="hint">{tr("Only selected apps use the VPN. Other apps connect directly.")}</p>}
      <div className="app-bypass-filters">
        <div className="app-filter-pills" role="group" aria-label={tr("App filter")}>
          <button
            type="button"
            data-active={filter === "all" || undefined}
            aria-pressed={filter === "all"}
            onClick={() => setFilter("all")}
          >
            {tr("All apps")}
          </button>
          <button
            type="button"
            data-active={filter === "selected" || undefined}
            aria-pressed={filter === "selected"}
            onClick={() => setFilter("selected")}
          >
            {tr("Selected · {n}", { n: apps.length })}
          </button>
        </div>
        <label className="app-system-toggle">
          <input
            type="checkbox"
            checked={showSystem}
            onChange={(event) => setShowSystem(event.target.checked)}
          />
          <span>{tr("System apps")}</span>
        </label>
      </div>

      <div
        className="app-list"
        role="group"
        aria-label={tr("Installed applications")}
        aria-busy={loading}
      >
        {loading && !catalog ? (
          Array.from({ length: 6 }, (_, index) => (
            <div key={index} className="app-row app-row-skeleton" aria-hidden="true">
              <span className="app-icon-skeleton" />
              <span className="app-copy">
                <span className="app-line-skeleton" />
                <span className="app-line-skeleton app-line-short" />
              </span>
            </div>
          ))
        ) : error && !catalog ? (
          <div className="app-state app-state-error" role="alert">
            <Icon name="alert" size={20} />
            <strong>{tr("Couldn’t load installed apps")}</strong>
            <p>{error}</p>
            <button
              type="button"
              className="btn btn-ghost btn-small"
              onClick={() => void load(true)}
            >
              {tr("Try again")}
            </button>
          </div>
        ) : (
          <>
            {error && (
              <div className="app-inline-warning" role="status">
                <Icon name="alert" size={14} />
                <span>{error}</span>
              </div>
            )}
            {(missing.length + chosen.length > 0) &&
              <h3 className="privacy-section">{tr("Selected ({n})", { n: missing.length + chosen.length })}</h3>}
            {missing.map((pkg) => (
              <AppRow
                key={`missing:${pkg}`}
                app={{
                  package: pkg,
                  label: labelFor(pkg),
                  system: false,
                  icon: "",
                  missing: true,
                }}
                checked
                onToggle={() => toggle(pkg)}
              />
            ))}
            {chosen.map(app => <AppRow key={app.package} app={app} checked onToggle={() => toggle(app.package)} />)}
            {suggested.length > 0 && <h3 className="privacy-section">{tr("Suggested")}</h3>}
            {suggested.map(app => <AppRow key={app.package} app={app} checked={false} onToggle={() => toggle(app.package)} />)}
            {others.length > 0 && <h3 className="privacy-section">{tr("Available ({n})", { n: others.length })}</h3>}
            {others.map((app) => (
              <AppRow
                key={app.package}
                app={app}
                checked={selectedSet.has(app.package)}
                onToggle={() => toggle(app.package)}
              />
            ))}
            {rowCount === 0 && (
              <div className="app-state">
                <Icon name="search" size={20} />
                <strong>
                  {catalog && catalog.length === 0
                    ? tr("No installed apps found")
                    : filter === "selected" && apps.length === 0
                      ? tr("No apps selected yet")
                      : tr("No apps match your search")}
                </strong>
                <p>
                  {filter === "selected" && apps.length === 0
                    ? tr("Switch to All apps and pick the apps you want to configure.")
                    : tr("Try a different name or package ID, or add a package manually below.")}
                </p>
              </div>
            )}
          </>
        )}
      </div>

      <div className="app-bypass-actions">
        <button
          type="button"
          className="btn btn-ghost btn-small"
          disabled={!canSelectVisible || loading}
          onClick={selectVisible}
        >
          {tr("Select shown")}
        </button>
        <button
          type="button"
          className="btn btn-ghost btn-small"
          disabled={!apps.length}
          onClick={() => onApps([])}
        >
          {tr("Clear all")}
        </button>
        {atLimit && (
          <span className="field-warn">
            {tr("Limit of {n} apps reached.", { n: MAX_BYPASS_APPS })}
          </span>
        )}
      </div>

      <div className="app-bypass-mode">
        <span className="field-label">{tr("Split-tunnel mode")}</span>
        <Segmented
          value={mode}
          options={[
            { value: "exclude", label: tr("Bypass selected") },
            { value: "only", label: tr("Only selected") },
          ]}
          onChange={(value) => onMode(value)}
        />
        <p className="hint">
          {mode === "only"
            ? tr("Only selected apps are routed through the VPN. Every other app, including Duru VPN, uses your normal connection.")
            : tr("Selected apps use your normal internet connection outside the VPN. Every other app is routed through Duru VPN.")}
        </p>
      </div>

      <div className="app-manual">
        <label htmlFor="app-manual-package" className="field-label">
          {tr("Add package ID manually")}
        </label>
        <div className="app-manual-row">
          <input
            id="app-manual-package"
            className="input mono"
            dir="ltr"
            value={manual}
            onChange={(event) => {
              setManual(event.target.value);
              setManualError(null);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                addManual();
              }
            }}
            placeholder="com.example.app"
            spellCheck={false}
            autoComplete="off"
          />
          <button
            type="button"
            className="btn btn-ghost btn-small"
            disabled={!manual.trim()}
            onClick={addManual}
          >
            {tr("Add")}
          </button>
        </div>
        {manualError && (
          <p className="field-error" role="alert">
            {manualError}
          </p>
        )}
        <p className="hint">
          {tr("Use this for apps hidden from the list. Changes save automatically and restart a connected VPN.")}
        </p>
      </div>
    </section>
  );
}
