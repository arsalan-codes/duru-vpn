import { RouteIcon } from "./RouteIcon";
import catalog from "../../../src/engine/services.json";
import { useState } from "react";
import { native } from "../bridge";
import { Icon } from "../icons";
import { Switch } from "./ui";
import { dnsName, resolvers, validResolver } from "../privacy";
import { killSwitchLabel } from "../uiux";
import type { Settings, UiState } from "../types";
import { tr } from "../i18n";
import "./privacy.css";

type Patch = (settings: Partial<Settings>) => void;
export type Rotation = { enabled: boolean; change: (enabled: boolean) => void };

function Choice({ label, detail, selected, choose }: {
  label: React.ReactNode; detail?: string; selected: boolean; choose: () => void;
}) {
  return <button className="line choice" aria-pressed={selected} onClick={choose}>
    <div>{label}{detail && <small>{detail}</small>}</div>
    {selected && <Icon name="check" size={20}/>}
  </button>;
}

function Options({ enabled, recommended, change }: {
  enabled: boolean; recommended?: boolean; change: (enabled: boolean) => void;
}) {
  return <div className="privacy-options">
    <Choice label={recommended ? tr("On (Recommended)") : tr("On")} selected={enabled} choose={() => !enabled && change(true)} />
    <Choice label={tr("Off")} selected={!enabled} choose={() => enabled && change(false)} />
  </div>;
}

export function BypassSwitch({ settings, patch }: { settings: Settings; patch: Patch }) {
  return <>
    <div className="line">
      <div>{tr("Bypass")}</div>
      <Switch label={tr("Bypass")} checked={settings.bypass_enabled}
        onChange={bypass_enabled => patch({ bypass_enabled })} />
    </div>
    <p className="privacy-note">{settings.bypass_enabled
      ? tr("Direct connections can reveal your IP. Only exclude services you trust.")
      : tr("All split routes are off. Your selection is saved for later.")}</p>
  </>;
}

function DnsPanel({ draft, patch }: {draft: Settings; patch: Patch}) {
  const name = dnsName(draft);
  const [custom, setCustom] = useState(name === "Custom");
  const [address, setAddress] = useState(name === "Custom" ? draft.tun_dns_addr : "");
  const valid = validResolver(address.trim());
  function select(ip: string) {
    setCustom(false);
    if (ip) {
      if (draft.tun_dns !== "over-tcp" || ip !== draft.tun_dns_addr)
        patch({ tun_dns: "over-tcp", tun_dns_addr: ip });
    } else if (draft.tun_dns !== "virtual") patch({ tun_dns: "virtual" });
  }
  function apply() {
    if (valid && (name !== "Custom" || draft.tun_dns_addr !== address.trim())) {
      select(address.trim());
      setCustom(!resolvers.some(item => item.ip === address.trim()));
    }
  }
  return <>
    <div className="privacy-options">
      {resolvers.map(({ name: label, ip, detail }) => <Choice key={label}
        label={ip ? label : tr("Auto (Recommended)")}
        detail={ip ? ip + " · " + tr(detail) : tr(detail)}
        selected={label === name} choose={() => select(ip)} />)}
      <Choice label={tr("Custom")} detail={tr("Use a DNS server by IP address")} selected={name === "Custom"}
        choose={() => setCustom(true)} />
      {custom && <div className="resolver-input">
        <label htmlFor="resolver">{tr("DNS server IPv4 address")}</label>
        <input id="resolver" className="input mono" inputMode="decimal" autoComplete="off"
          placeholder={tr("e.g. 1.0.0.1")} maxLength={15} value={address} autoFocus
          aria-invalid={!valid && !!address}
          onChange={e => setAddress(e.target.value)}
          onBlur={apply} onKeyDown={e => { if (e.key === "Enter") e.currentTarget.blur(); }} />
        {!valid && <small role="status">{tr("Enter a valid IPv4 address. {name} remains selected.", { name: tr(name) })}</small>}
      </div>}
    </div>
    <p className="privacy-note">{tr("A selected resolver receives standard DNS queries over TCP through the tunnel. It must accept TCP on port 53. If it is unreachable, choose Auto.")}</p>
    <p className="privacy-note">{tr("Private DNS and apps with built-in encrypted DNS may use a different resolver.")}</p>
    {name === "Direct" && <p className="privacy-note">{tr("Your configuration specifies direct DNS. Choose Auto to keep name resolution inside the route.")}</p>}
  </>;
}

export function killState(data: UiState, draft: Settings) {
  // In Local proxy mode the desktop kill switch guards nothing, so it
  // must not read as plain "On" in the settings list.
  return killSwitchLabel({
    mobile: data.mobile,
    tunEnabled: draft.tun_enabled,
    killSwitch: draft.tun_kill_switch,
    lockdown: data.lockdown,
  });
}

function AndroidLockdown({ data }: { data: UiState }) {
  const [error, setError] = useState("");
  return <>
    <div className="privacy-options">
      <div className="line"><div>{tr("Block connections without VPN")}</div><span>{tr(killState(data, data.settings))}</span></div>
      <button className="line privacy-link" onClick={() => {
        setError("");
        void native("vpn_privacy", { action: "vpn" }).catch(err => setError(String(err)));
      }}>{tr("Open Android VPN settings")} <Icon name="chevronRight" size={17}/></button>
    </div>
    {error && <p role="alert" className="field-error">{error}</p>}
    <p className="privacy-note">{tr("Open the gear next to Duru VPN. Enable Always-on VPN, then Block connections without VPN. To turn the kill switch off, disable blocking there.")}</p>
    <p className="privacy-note">{tr("Android enforces this even if Duru VPN stops. Internet access may stay blocked until you connect manually, including after a reboot. Bypassed apps may also lose access.")}</p>
    {data.lockdown == null && <p className="privacy-note">{tr("Connect on Android 10 or later to verify the system setting here. On older versions, check Android settings.")}</p>}
  </>;
}

export function PrivacyPanel({ panel, draft, patch, data, rotation }: {
  panel: number; draft: Settings; patch: Patch; data: UiState; rotation: Rotation;
}) {
  return <section className="privacy-panel">
    {panel === 12 ? <>
      <Options enabled={rotation.enabled} change={rotation.change} />
      <p className="privacy-note">{tr("Show the next available graph every 20 seconds while connected. Rotation pauses when you inspect a sample, open Bypass or leave the dashboard.")}</p>
      <p className="privacy-note">{tr("Latency uses an HTTPS check through the tunnel. Loss appears after you run a UDP test.")}</p>
    </> : <>
      {!data.mobile && !draft.tun_enabled && <p className="privacy-note">{tr("Enable System Tunnel to apply these settings. Local proxy mode only covers apps that use the proxy.")}</p>}
      {panel === 13 && <DnsPanel draft={draft} patch={patch}/>}
      {panel === 14 && <>
        <Options enabled={draft.ip_leak_protection} recommended change={ip_leak_protection => patch({ip_leak_protection})}/>
        <p className="privacy-note">{data.mobile
          ? tr("Keep IPv4 and IPv6 inside the VPN and prevent apps from explicitly switching to a physical network. Off lets apps request a direct network.")
          : tr("Block DNS and IPv6 packets that escape the System Tunnel. Turning this off keeps the standard routing rules.")}</p>
        <p className="privacy-note">{tr("Explicit bypass rules still apply. Use Internet Kill Switch for additional protection.")}</p>
        {data.mobile && data.privateDns === "hostname" && <>
          <p className="privacy-note" role="alert">{tr("Android Private DNS is set to a hostname{name}. It can override the VPN resolver and leak DNS queries; set Private DNS to Off or Automatic for full DNS protection.", { name: data.privateDnsSpecifier ? " (" + data.privateDnsSpecifier + ")" : "" })}</p>
          <button type="button" className="line privacy-link" onClick={() => {
            void native("vpn_privacy", { action: "private_dns" }).catch(() => undefined);
          }}>{tr("Open Private DNS settings")}<Icon name="chevronRight" size={17}/></button>
        </>}
        {data.guarded != null && data.guarded !== draft.ip_leak_protection &&
          <p className="privacy-note">{data.guarded
            ? tr("Current tunnel protection is on. Changes take effect on reconnect.")
            : tr("Current tunnel protection is off. Changes take effect on reconnect.")}</p>}
      </>}
      {panel === 15 && (data.mobile ? <AndroidLockdown data={data}/> : <>
        <Options enabled={draft.tun_kill_switch} recommended change={tun_kill_switch => patch({tun_kill_switch})}/>
        <p className="privacy-note">{data.platform === "windows"
          ? tr("Block traffic outside the Windows System Tunnel while it is up, including during route failures. Engine traffic, DHCP and configured bypass ranges and processes remain allowed. Disconnect removes the rules. System Tunnel requires administrator.")
          : tr("Block traffic outside the System Tunnel with nftables while its rules are installed, including during route failures. Engine traffic, DHCP and configured exclusions remain allowed. Disconnect removes the rules.")}</p>
      </>)}
    </>}
  </section>;
}

export function ServiceList({ draft, patch, lockdown }: {
  draft: Settings; patch: Patch; lockdown?: boolean | null;
}) {
  const [query, setQuery] = useState("");
  const names = draft.bypass_services ?? [];
  const needle = query.trim().toLowerCase();
  const matches = Object.entries(catalog).filter(([name, domains]) =>
    [name, ...domains].some(term => term.toLowerCase().includes(needle)));
  const disabled = draft.tun_dns !== "virtual" || draft.bypass_mode === "only" || lockdown === true;
  return <section className="privacy-panel">
    <div className="resolver-input">
      <input className="input" type="search" aria-label={tr("Search services")} placeholder={tr("Search services or domains")}
        value={query} onChange={event => setQuery(event.target.value)} />
    </div>
    <p className="privacy-note">{tr("Selected domains and subdomains use direct DNS and web connections on TCP ports 80 and 443. This can reveal your IP. Shared IPs, QUIC and names hidden by encrypted DNS stay on the VPN.")}</p>
    <p className="privacy-note" role="status">{disabled
      ? tr("Service bypass is inactive. Requires Android 10+, Auto DNS, Bypass selected mode and Android blocking off. Reconnect after changing Android blocking.")
      : tr("Requires Android 10+, Auto DNS, Bypass selected mode and Android blocking off. Reconnect after changing Android blocking.")}</p>
    {[true, false].map(selected => {
      const rows = matches.filter(([name]) => names.includes(name) === selected);
      return rows.length > 0 && <div key={String(selected)}>
        <h3 className="privacy-section">{selected ? tr("Selected ({n})", { n: rows.length }) : tr("Available ({n})", { n: rows.length })}</h3>
        {rows.map(([name, domains]) =>
          <Choice key={name} selected={selected} label={<><RouteIcon name={name}/>{name}</>} detail={domains.join(" · ")}
            choose={() => patch({ bypass_services: selected ? names.filter(item => item !== name) : [...names, name] })} />
        )}
      </div>;
    })}
    {!matches.length && <p className="privacy-note">{tr("No matching services")}</p>}
  </section>;
}
