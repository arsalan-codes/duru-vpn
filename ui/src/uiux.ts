/**
 * Pure presentation logic for the UI/UX fixes: pause honesty on every
 * platform, kill-switch labelling, the step-by-step chain builder and
 * uptime that does not count paused (direct/blocked) time.
 */
import { tr } from "./i18n.ts";


export type PauseKind = "direct" | "blocked";

/**
 * What Pause actually does to traffic, as the UI must say it.
 * Pause is direct and unprotected with the engine warm on Android,
 * Windows and Linux alike. The one exception is Android lockdown
 * ("Block connections without VPN"), where direct traffic is
 * impossible and Pause stays fail-closed. `direct` is the native
 * service's own report when available and wins over inference.
 */
export function pauseKind(input: {
  mobile: boolean;
  lockdown?: boolean | null;
  direct?: boolean | null;
}): PauseKind {
  if (input.direct === true) return "direct";
  if (input.direct === false) return "blocked";
  if (input.mobile && input.lockdown === true) return "blocked";
  return "direct";
}

/**
 * Kill-switch label for the settings list. On desktop the switch only
 * guards the System Tunnel; in Local proxy mode it blocks nothing, so
 * "On" alone would promise protection that is not there.
 */
export function killSwitchLabel(input: {
  mobile: boolean;
  tunEnabled: boolean;
  killSwitch: boolean;
  lockdown?: boolean | null;
}): string {
  if (input.mobile) {
    return input.lockdown == null
      ? tr("Check Android")
      : input.lockdown
        ? "On"
        : "Off";
  }
  if (!input.tunEnabled) {
    return input.killSwitch
      ? tr("Inactive · needs System Tunnel")
      : tr("Off · needs System Tunnel");
  }
  return input.killSwitch ? "On" : "Off";
}

export const CHAIN_ENGINES = [
  "aether",
  "proton",
  "tor",
  "psiphon",
  "subscription",
  "lantern",
] as const;

export function chainEngineLabel(name: string): string {
  return name === "proton"
    ? "Proton VPN"
    : name === "subscription"
      ? "Subscriptions"
      : name.charAt(0).toUpperCase() + name.slice(1);
}

export interface ChainHopOption {
  name: string;
  disabled: boolean;
  /** Why this hop cannot go here, or a caution when it can. */
  note: string | null;
}

/**
 * Options for one position of the step-by-step chain builder.
 * Impossible combinations are disabled with the reason beside them
 * instead of being buried in a hundred-entry dropdown:
 * - no engine twice;
 * - Proton needs UDP: first, or directly after Aether, never after
 *   Lantern or any other hop;
 * - Tor with bridges must be first;
 * - Linux System Tunnel chains only support Aether → Proton VPN.
 */
export function chainHopOptions(input: {
  position: number;
  chosen: readonly string[];
  platform: string;
  tunEnabled: boolean;
  bridgesEnabled: boolean;
}): ChainHopOption[] {
  const { position, chosen, platform, tunEnabled, bridgesEnabled } = input;
  const linuxTun = platform === "linux" && tunEnabled;
  return CHAIN_ENGINES.map((name) => {
    let note: string | null = null;
    let disabled = false;
    if (chosen.includes(name)) {
      disabled = true;
      note = tr("Already in this chain");
    } else if (linuxTun && position === 0 && name !== "aether") {
      disabled = true;
      note = tr("Linux System Tunnel chains start with Aether");
    } else if (linuxTun && position === 1 && name !== "proton") {
      disabled = true;
      note = tr("Linux System Tunnel chains end with Proton VPN");
    } else if (linuxTun && position >= 2) {
      disabled = true;
      note = tr("Linux System Tunnel supports two hops");
    } else if (
      name === "proton" &&
      position > 0 &&
      chosen[position - 1] !== "aether"
    ) {
      disabled = true;
      note =
        chosen[position - 1] === "lantern"
          ? tr("Proton VPN needs UDP and cannot follow Lantern")
          : tr("Proton VPN needs UDP: place it first or after Aether");
    } else if (name === "tor" && bridgesEnabled && position > 0) {
      disabled = true;
      note = tr("Tor with bridges must be the first hop");
    } else if (name === "subscription" && position > 0) {
      note = tr("TUIC, Hysteria2 and WireGuard servers need the first hop");
    } else if (name === "lantern") {
      note = tr("First connection can take several minutes");
    } else if (name === "proton" && position === 0) {
      note = tr("Needs UDP");
    }
    return { name, disabled, note };
  });
}

/** A chain the builder may apply: two or three compatible hops. */
export function validChain(input: {
  chain: readonly string[];
  platform: string;
  tunEnabled: boolean;
  bridgesEnabled: boolean;
}): boolean {
  const { chain } = input;
  if (chain.length < 2 || chain.length > 3) return false;
  return chain.every((name, position) => {
    const option = chainHopOptions({
      ...input,
      position,
      chosen: chain.slice(0, position),
    }).find((item) => item.name === name);
    return option != null && !option.disabled;
  });
}

/**
 * Connected seconds excluding paused time, so the uptime shown after
 * Resume does not claim the direct/blocked pause was protected time.
 */
export function connectedSeconds(input: {
  startedAt?: number | null;
  pausedMs: number;
  nowMs: number;
}): number | null {
  if (!input.startedAt) return null;
  const elapsed = input.nowMs - input.startedAt * 1000 - input.pausedMs;
  return Math.max(0, Math.floor(elapsed / 1000));
}

export function formatConnectedTime(
  totalSeconds: number | null,
  labels: { na: string; hm: string; ms: string; s: string },
): string {
  if (totalSeconds == null) return labels.na;
  const h = Math.floor(totalSeconds / 3600);
  const m = Math.floor(totalSeconds / 60) % 60;
  const s = totalSeconds % 60;
  const fill = (text: string) =>
    text
      .replaceAll("{h}", String(h))
      .replaceAll("{m}", String(m))
      .replaceAll("{s}", String(s));
  if (h > 0) return fill(labels.hm);
  if (totalSeconds >= 60) return fill(labels.ms);
  return fill(labels.s);
}

/** Display label for a DNS tunnel provider. Proper names stay Latin. */
export function dnsProviderLabel(name: string): string {
  switch (name) {
    case "masterdns": return "MasterDNS";
    case "stormdns": return "StormDNS";
    case "dnstt": return "DNSTT";
    case "vaydns": return "VayDNS";
    case "soar": return "Soar";
    default: return "DNS Tunnel";
  }
}

/**
 * Extra sub-label while the VPN is still connected but the exit watchdog
 * sees a degraded route or is verifying a replacement. Empty for healthy
 * or unknown states so the normal route · uptime line stays unchanged.
 */
export function routeHealthNote(
  state: string | null | undefined,
  labels: { degraded: string; switching: string },
): string {
  if (state === "degraded") return labels.degraded;
  if (state === "switching") return labels.switching;
  return "";
}
