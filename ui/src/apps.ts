import type { InstalledApp } from "./types";

export const MAX_BYPASS_APPS = 512;

/**
 * Android package IDs have at least two dot-separated segments. Each segment
 * starts with an ASCII letter and continues with letters, digits or `_`.
 */
export function validPackageName(name: string): boolean {
  if (!name || name.length > 255) return false;
  const segments = name.split(".");
  if (segments.length < 2) return false;
  return segments.every(
    (segment) => /^[A-Za-z][A-Za-z0-9_]*$/.test(segment),
  );
}

export function normalizePackages(values: string[]): string[] {
  const out: string[] = [];
  for (const raw of values) {
    const value = raw.trim();
    if (!value || out.includes(value)) continue;
    out.push(value);
  }
  return out;
}

export function sortInstalledApps(apps: InstalledApp[]): InstalledApp[] {
  return [...apps].sort(
    (a, b) =>
      a.label.localeCompare(b.label, undefined, { sensitivity: "base" }) ||
      a.package.localeCompare(b.package),
  );
}

export function filterInstalledApps(
  apps: InstalledApp[],
  query: string,
  showSystem: boolean,
  selected: Set<string> | null,
): InstalledApp[] {
  const needle = query.trim().toLowerCase();
  return apps.filter((app) => {
    if (selected) {
      if (!selected.has(app.package)) return false;
    } else if (!showSystem && app.system) {
      return false;
    }
    if (!needle) return true;
    return (
      app.label.toLowerCase().includes(needle) ||
      app.package.toLowerCase().includes(needle)
    );
  });
}

// Never infer consent from usage. Only suggest visible, installed packages
// that are not already selected, in Android's recent foreground-use order.
export function appGroups(visible: InstalledApp[], selected: Set<string>, recent: string[]) {
  const available = new Map(visible.filter(app => !selected.has(app.package))
    .map(app => [app.package, app]));
  const suggested: InstalledApp[] = [];
  for (const id of recent) {
    const app = available.get(id);
    if (!app) continue;
    suggested.push(app);
    available.delete(id);
    if (suggested.length === 5) break;
  }
  return {
    chosen: visible.filter(app => selected.has(app.package)),
    suggested,
    others: [...available.values()],
  };
}
