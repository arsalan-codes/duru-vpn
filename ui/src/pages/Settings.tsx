import { RouteIcon } from "../components/RouteIcon";
import { ServiceList, PrivacyPanel, BypassSwitch, killState, type Rotation } from "../components/Privacy";
import { dnsName } from "../privacy";
import {Psiphon} from "../components/Psiphon";
import {ProtonLogin,Support,Servers,native,library,proxyKinds} from "../components/Services";
import { useEffect, useState } from "react";
import type { CSSProperties } from "react";
import { backend } from "../bridge";
import { parseListen } from "../format";
import { Icon } from "../icons";
import type { Translate } from "../i18n";
import type { ThemeMode } from "../theme";
import { themeLabel } from "../theme";
import { AppearancePanel } from "../components/Appearance";
import { AppBypassPanel } from "../components/AppBypass";
import { ProcessBypassPanel } from "../components/ProcessBypass";
import { PairSharePanel } from "../components/PairShare";
import { ShareAppPanel } from "../components/ShareApp";
import type { BridgeEntry, BridgeReport, Busy, Settings, UiState } from "../types";
import {
  Badge,
  CopyButton,
  Notice,
  Segmented,
  Spinner,
  Stepper,
  Switch,
} from "../components/ui";

const panels = ["Connection Mode","Tor Circuits","Connection Behavior","Local Proxy","Configuration","System Tunnel","Tor Bridges","Bypass","App Updates","Feedback","Service Access","Appearance","Graph Rotation","DNS Service","IP Leak Protection","Internet Kill Switch","About Duru VPN","Pair & Share","Share Duru VPN"];
const modes = [
  ["auto","Auto"], ["subscription","Subscriptions"], ["tor","Tor"], ["aether","Aether"],
  ["psiphon","Psiphon"], ["proton","Proton VPN"], ["lantern","Lantern"], ["chain","Chain"],
] as const;
const engines = ["aether","proton","tor","psiphon","subscription","lantern"];
const routes: string[][] = [];
for (const first of engines) {
  for (const second of engines) {
    if (second === first || (second === "proton" && first !== "aether")) continue;
    routes.push([first,second]);
    for (const third of engines) {
      if (third === first || third === second || (third === "proton" && second !== "aether")) continue;
      routes.push([first,second,third]);
    }
  }
}
routes.sort((a,b) => a.length - b.length);

export function SettingsPage({
  onDone, onLogs, initialPanel, onConnectAfterSave,
  t,
  data,
  draft,
  dirty,
  busy,
  onPatch,
  onEditText,
  saveError,
  onDiscard,
  onOpenConfig,
  onCopied,
  theme,
  rotation,
  onTheme,
}: {
  initialPanel: number;
  onConnectAfterSave: () => void;
  onDone: () => void;
  onLogs: () => void;
  t: Translate;
  theme: ThemeMode;
  rotation: Rotation;
  onTheme: (mode: ThemeMode) => void;
  data: UiState;
  draft: Settings;
  dirty: boolean;
  busy: Busy;
  onPatch: (patch: Partial<Settings>) => void;
  onEditText: (editing: boolean) => void;
  saveError: string | null;
  onDiscard: () => void;
  onOpenConfig: () => void;
  onCopied: (ok: boolean) => void;
}) {
  const [websites, setWebsites] = useState(false);
  const [panel,setPanel] = useState(initialPanel);
  useEffect(() => {
    document.querySelector(".page-body")?.scrollTo(0,0);
    onEditText(false);
  },[panel,onEditText]);
  const windows = data.platform === "windows";
  const listen = parseListen(draft.socks_listen);
  const timeoutFill = Math.min(
    100,
    Math.max(0, ((draft.connect_timeout_s - 5) / 55) * 100),
  );
  const tunCapError = Boolean(
    data.error?.includes("CAP_NET_ADMIN") ||
      data.logs.some((line) => line.includes("CAP_NET_ADMIN")) ||
      (data.platform === "windows" &&
        /administrator|wintun|sing-box/i.test(
          [data.error ?? "", ...data.logs.slice(-40)].join("\n"),
        )),
  );

  const [bridgeReport, setBridgeReport] = useState<BridgeReport | null>(null);
  const [probing, setProbing] = useState(false);
  const [probeError, setProbeError] = useState<string | null>(null);
  const [probeDone, setProbeDone] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [feedNotice, setFeedNotice] = useState<string | null>(null);
  const [pending,setPending] = useState<{backend: Settings["backend"]; chain: string[]} | null>(null);
  const selected = pending?.backend ?? draft.backend;
  const mode = selected === "xray" || selected === "sing-box" ? "subscription" : selected;
  const order = pending?.chain ?? draft.chain;
  const includes = (name:string) => selected === name || (selected === "chain" && order.includes(name));
  const [libraries,available] = useState<Record<string,boolean>>({});
  const [protonReady,setProtonReady] = useState(false);
  const [profileReady, setProfileReady] = useState(false);
  const [profileSetup, setProfileSetup] = useState(false);
  const [providerConfig, setProviderConfig] = useState("");
  const [serverList, setServerList] = useState("");
  const [profileError, setProfileError] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  useEffect(() => {
    if (panel !== 0) return;
    for (const kind of proxyKinds) void library(kind).then(c=>available(old=>({...old,[kind]:!!c.feeds.length}))).catch(()=>undefined);
    void backend.protonProfileReady().then(setProtonReady).catch(() => undefined);
    void backend.psiphonProfileReady().then(setProfileReady).catch(() => undefined);
  }, [panel]);

  function selectRoute(engine: Settings["backend"], chain: string[] = [], imported?: string) {
    setProfileError(null);
    setProfileSetup(false);
    const hops = engine === "chain" ? chain : [engine];
    // Keep the working proxy up while the user refreshes Proton's directory.
    // They can choose a new server or explicitly reuse the installed profile.
    if (!imported && data.engine === "running" && hops.includes("proton")) {
      setPending({backend:engine,chain});
      return;
    }
    if (!hops.length || proxyKinds.some(k=>hops.includes(k)&&k!==imported&&!libraries[k]) || (hops.includes("proton") && !protonReady && imported !== "proton")
        || (hops.includes("psiphon") && !profileReady && imported !== "psiphon")) {
      setPending({backend:engine,chain});
      return;
    }
    setPending(null);
    const patch: Partial<Settings> = {backend:engine};
    if (engine === "chain") {
      patch.chain = chain;
      if (chain.includes("aether")) patch.aether_mode = "aether";
      if (chain.indexOf("aether") > 0) patch.aether_protocol = "masque";
    }
    onPatch(patch);
    if (initialPanel === 0 && data.managed) onConnectAfterSave();
    return true;
  }

  async function importProton(file:File) {
    setImporting(true);
    setProfileError(null);
    try {
      if (file.size > 32768) throw new Error("The profile exceeds 32 KiB.");
      await backend.importProtonProfile(await file.text());
      setProtonReady(true);
      selectRoute(selected,order,"proton");
    } catch (error) {
      setProfileError(error instanceof Error ? error.message : String(error));
    } finally { setImporting(false); }
  }

  const importProfile = async () => {
    setImporting(true);
    setProfileError(null);
    try {
      await backend.importPsiphonProfile(providerConfig, serverList);
      setProviderConfig("");
      setServerList("");
      setProfileReady(true);
      setProfileSetup(false);
      selectRoute(selected,order,"psiphon");
    } catch (error) {
      setProfileError(String(error instanceof Error ? error.message : error));
    } finally {
      setImporting(false);
    }
  };

  const nowSec = Date.now() / 1000;
  const ageMinutes = (at?: number | null): string | number =>
    at && at > 0 ? Math.max(0, Math.round((nowSec - at) / 60)) : "—";

  const [query, setQuery] = useState("");
  const [scope, setScope] = useState("all");
  const [readError, setReadError] = useState("");
  const signature = panel === 6 ? JSON.stringify(
    Object.entries(data.settings).filter(([key]) => key.startsWith("bridge"))
  ) : "";
  useEffect(() => {
    if (panel !== 6 || probing || updating) return;
    let active = true;
    let timer = 0;
    async function read() {
      try {
        if (document.hidden) return;
        const report = await backend.bridgesReport();
        if (active) { setBridgeReport(report); setReadError(""); }
      } catch (error) {
        if (active) setReadError(String(error));
      } finally {
        if (active) timer = window.setTimeout(read, 15_000);
      }
    }
    void read();
    return () => { active = false; window.clearTimeout(timer); };
  }, [signature, panel, probing, updating]);

  const entries = bridgeReport?.entries ?? [];
  const verified = (entry: BridgeEntry) => entry.available && entry.last_ok &&
    entry.probed_at && nowSec - entry.probed_at <= 86400;
  const healthy = entries.filter(verified).length;
  const matching = entries.filter(entry => {
    if (scope === "verified" && !verified(entry)) return false;
    if (scope === "failed" && entry.available && entry.last_ok !== false) return false;
    if (scope === "new" && (!entry.available || entry.last_ok != null)) return false;
    return [entry.address, entry.transport, entry.source, entry.provider]
      .join(" ").toLowerCase().includes(query.trim().toLowerCase());
  });

  const runProbe = async () => {
    setProbing(true);
    setProbeError(null);
    setProbeDone(false);
    setFeedNotice(null);
    try {
      const report = await backend.bridgesProbe();
      setBridgeReport(report);
      setProbeDone(true);
    } catch (err) {
      setProbeError(String(err instanceof Error ? err.message : err));
    } finally {
      setProbing(false);
    }
  };

  const updateList = async () => {
    setUpdating(true);
    setProbeError(null);
    setProbeDone(false);
    setFeedNotice(null);
    try {
      setBridgeReport(await backend.bridgesUpdate());
      setFeedNotice(t("bridges.updateDone"));
    } catch (err) {
      setProbeError(String(err instanceof Error ? err.message : err));
    } finally {
      setUpdating(false);
    }
  };

  const bridgeStatus = (entry: BridgeEntry): string => {
    if (!entry.available) return t("bridges.noPt");
    if (entry.last_ok === true) {
      const parts = [`${t("bridges.score")} ${entry.score ?? "—"}`];
      if (entry.bootstrap_ms != null) {
        parts.push(`${t("bridges.bootstrap")} ${(entry.bootstrap_ms / 1000).toFixed(1)}s`);
      }
      if (entry.latency_ms != null) {
        parts.push(`${t("bridges.latency")} ${entry.latency_ms}ms`);
      }
      return parts.join(" · ");
    }
    if (entry.last_ok === false) return t("bridges.failed");
    return t("bridges.notProbed");
  };

  return (
    <div
      className="settings"
      onFocusCapture={(event) => {
        if (event.target.matches("textarea, input:not([type=range]):not([type=file]):not([type=checkbox]):not([type=radio]):not([type=search])")) onEditText(true);
      }}
      onBlurCapture={(event) => {
        if (event.target.matches("textarea, input:not([type=range]):not([type=file]):not([type=checkbox]):not([type=radio]):not([type=search])")) onEditText(false);
      }}
    >
      <header className="bar">
        <button disabled={importing} onClick={() => panel < 0 ? onDone() : setPanel(-1)}>{panel < 0 ? "Done" : "‹ Back"}</button>
        <strong>{panels[panel] ?? "Settings"}</strong>
      </header>
      {panel < 0 && <nav className="preferences">
        <h3>Connection</h3>
        {[0,1,2,6,3,5,4].map(i => data.mobile && i === 5 ? null :
          <button key={i} className="line" onClick={()=>setPanel(i)}>
            {panels[i]}<span>{i===0 ? modes.find(([id]) => id === mode)?.[1] : i===6 ? draft.bridges_enabled ? "On" : "Off" : i===5 ? draft.tun_enabled ? "On" : "Off" : ""}</span>
            <Icon name="chevronRight" size={17}/>
          </button>)}
        {windows && <p className="hint">Windows System Tunnel routes every app and requires running Duru VPN as administrator. Without it, only apps using the local proxy at {draft.socks_listen} are covered and other traffic stays direct.</p>}
        <h3>Privacy</h3>
        {[
          { id: 13, value: dnsName(draft) },
          { id: 14, value: draft.ip_leak_protection ? "On" : "Off" },
          { id: 15, value: killState(data, draft) },
          { id: 7, value: !draft.bypass_enabled ? "Off" : data.mobile
            ? draft.bypass_mode === "only" ? draft.bypass_apps.length + " VPN only" : (draft.bypass_apps.length + (draft.bypass_services?.length ?? 0)) + " selected"
            : (draft.bypass.length + (draft.bypass_processes?.length ?? 0)) + (draft.bypass_lan ? " + LAN" : " configured") },
        ].map(({id, value}) =>
          <button key={id} className="line" onClick={() => setPanel(id)}>
            {panels[id]}<span>{value}</span><Icon name="chevronRight" size={17}/>
          </button>)}
        <h3>Sharing</h3>
        <button className="line" onClick={()=>setPanel(17)}>Pair &amp; Share<span>{draft.share_enabled ? "On" : "Off"}</span><Icon name="chevronRight" size={17}/></button>
        <button className="line" onClick={()=>setPanel(18)}>Share Duru VPN<span>QR code</span><Icon name="chevronRight" size={17}/></button>
        <h3>Personalization</h3>
        <button className="line" onClick={()=>setPanel(12)}>Graph Rotation<span>{rotation.enabled ? "On" : "Off"}</span><Icon name="chevronRight" size={17}/></button>
        <button className="line" onClick={()=>setPanel(11)}>Appearance<span>{themeLabel(theme)}</span><Icon name="chevronRight" size={17}/></button>
        <h3>Diagnostics and support</h3>
        {[10,9,8].map(i=><button key={i} className="line" onClick={()=>setPanel(i)}>{panels[i]}<span/><Icon name="chevronRight" size={17}/></button>)}
        <button className="line" onClick={onLogs}>View Logs<span/><Icon name="chevronRight" size={17}/></button>
        <button className="line" onClick={() => setPanel(16)}>
          {panels[16]}<span>{data.version}</span><Icon name="chevronRight" size={17}/>
        </button>
      </nav>}
      {data.error && (
        <Notice title={t("notice.attention")}>{data.error}</Notice>
      )}

      <div className="settings-status" role="status">
        <Icon name={saveError ? "alert" : dirty || busy === "save" ? "activity" : "check"} size={16} />
        <span>{saveError || (busy === "save" ? "Applying settings…" : dirty ? "Applying when you finish editing…" : "Settings are saved automatically")}</span>
        {saveError && dirty && (
          <button type="button" className="btn btn-quiet" onClick={onDiscard}>Discard changes</button>
        )}
      </div>
      <div className="settings-grid">
        {panel >= 8 && panel <= 10 && <Support key={panel} panel={panel} data={data}/>}
        {panel === 16 && (
          <section className="card form-card">
            <div className="card-head">
              <h2>Duru VPN</h2>
              <Badge>{data.version}{data.demo && " · Browser preview"}</Badge>
            </div>
            <p>Open-source VPN client for Android, Linux and Windows. Auto races Tor, Aether and the Psiphon, Proton VPN and subscription engines you have configured, using speed, latency and recent failures; Lantern and chains are manual only.</p>
            <p className="hint">In Connection Mode, choose Tor, Aether, Psiphon, Proton VPN, experimental Lantern or a subscription powered by Xray or sing-box, or chain up to three compatible engines.</p>
            <div className="path-row">
              <div>
                <span className="field-label">Source code · AGPL-3.0-only</span>
                <code className="path-value">github.com/arsalan-codes/duru-vpn</code>
              </div>
              <CopyButton value="https://github.com/arsalan-codes/duru-vpn" label="Copy project link" onResult={onCopied}/>
            </div>
            <button className="btn btn-quiet" onClick={() => setPanel(8)}>App Updates</button>
            <button className="btn btn-quiet" onClick={() => setPanel(9)}>Feedback</button>
          </section>
        )}
        {panel >= 12 && panel <= 15 && <PrivacyPanel panel={panel} draft={draft} patch={onPatch} data={data} rotation={rotation}/>}
        {panel === 7 && <div className="privacy-panel">
          <BypassSwitch settings={draft} patch={onPatch} />
          {data.mobile && draft.bypass_enabled && <div className="app-filter-pills bypass-kind">
            {[false, true].map(web => <button key={String(web)} data-active={websites === web || undefined}
              aria-pressed={websites === web} onClick={() => setWebsites(web)}>
              {web ? "Services" : "Apps"}</button>)}
          </div>}
          {data.lockdown && <p className="privacy-note">Android is blocking connections outside the VPN. Excluded apps may have no internet access.</p>}
        </div>}
        {panel === 11 && <AppearancePanel key={panel} mobile={data.mobile} sounds={data.sounds} theme={theme} onChange={onTheme}/>}
        {panel === 18 && <ShareAppPanel version={data.version} onCopied={onCopied} />}
        {panel === 17 && <PairSharePanel settings={draft} patch={onPatch} platform={data.platform} connected={data.engine === "running" || data.engine === "external"} onCopied={onCopied} />}
        {panel === 0 && (
        <section className="card form-card engine-card">
          <div className="card-head">
            <div>
              <h2>{t("engine.title")}</h2>
              <p>{t("engine.subtitle")}</p>
            </div>
            <span className="card-icon">
              <Icon name="shield" size={17} />
            </span>
          </div>

          <div className="form-field">
            <span className="field-label">{t("engine.backend")}</span>
            <div className="route-picker" role="group" aria-label="Connection mode">
              {modes.map(([id,label]) => <button key={id} type="button"
                disabled={importing} aria-pressed={mode === id}
                onClick={() => { if (id !== selected) selectRoute(id); }}>
                <RouteIcon name={id}/><span>{label}{id === "lantern" && <small>Experimental</small>}</span>
              </button>)}
            </div>
            <p className="hint">
              {selected === "chain" ? "Choose the entry and exit. Changes apply when all required profiles are ready."
                : selected === "proton" ? "Use a WireGuard profile from your Proton account."
                : selected === "lantern" ? "Radiance requests Smart Location with a persistent device ID. Free access and limits depend on Lantern. First connection can take several minutes while Lantern fetches its configuration."
                : mode === "subscription" ? "Duru chooses Xray or sing-box for each server in a mixed list."
                : selected === "auto"
                ? "Races Tor (direct and bridges), Aether, and the Psiphon, Proton VPN and subscription engines you have configured; Lantern and chains are manual only. Auto measures speed, timing variation and recent failures through Cloudflare and example.com. A manually pinned Tor bridge or protected SOCKS listener keeps Auto on Tor. Choose Tor for Tor-only routing."
                : selected === "psiphon"
                  ? "Uses the signed built-in Psiphon list by default. Allow up to three minutes."
                  : t(selected === "aether"
                  ? "engine.backend.aetherDesc"
                  : "engine.backend.torDesc")}

            </p>
          </div>

          {selected === "chain" && <div className="form-field">
            <label htmlFor="chain-hops" className="field-label">Engine order</label>
            <select id="chain-hops" className="input" value={order.join(", ")} disabled={importing}
              onChange={e=>selectRoute("chain",e.target.value.split(", "))}>
              <option value="" disabled>Choose a route</option>
              {routes.map(hops => <option key={hops.join()} value={hops.join(", ")}
                disabled={(data.platform === "linux" && draft.tun_enabled && hops.join() !== "aether,proton") || (draft.bridges_enabled && hops.indexOf("tor") > 0)}>
                {hops.map(name=>name === "proton" ? "Proton VPN" : name[0].toUpperCase()+name.slice(1)).join(" → ")}
              </option>)}
            </select>
            <p className="hint">Place subscriptions with TUIC or Hysteria2 first. Proton VPN needs UDP. Place it first or directly after Aether; it cannot follow Lantern. Lantern can be the entry or exit hop; its first connection in a chain can take several minutes. Chains use standalone Aether and select MASQUE when it follows another engine.</p>
            {draft.bridges_enabled && <p className="hint">Place Tor first when using bridges.</p>}
            {data.platform === "linux" && <p className="hint">Linux system tunneling supports Aether → Proton VPN. Other chains use the local proxy.</p>}
            {windows && <p className="hint">Windows System Tunnel requires administrator. With it off, chains use the local proxy at {draft.socks_listen}.</p>}
          </div>}
          {selected === "lantern" && data.platform === "linux" && draft.tun_enabled &&
            <p role="alert" className="field-error">Turn off System Tunnel to test Lantern in local proxy mode.</p>}
          {proxyKinds.map(kind=>(selected === "chain" ? includes(kind) : kind === mode) && <Servers key={kind} kind={kind} changed={ok=>{
            available(old=>({...old,[kind]:ok}));
            if(ok) selectRoute(selected === "chain" ? selected : kind,order,kind);
            else { setPending({backend:selected,chain:order}); setProfileError("Import another list before connecting."); }
          }}/>)}
          {includes("proton") && <div className="form-field">
            {pending && protonReady && <>
              <p className="hint">Your current route stays connected while you choose a Proton server.</p>
              <button type="button" className="btn btn-quiet" disabled={importing}
                onClick={() => selectRoute(selected, order, "proton")}>Use installed Proton profile</button>
            </>}
            <ProtonLogin connected={data.engine === "running"} changed={(ready,quick)=>{
              if(ready){setProtonReady(true);if(selectRoute(selected,order,"proton") && quick) onConnectAfterSave()}
              else void backend.protonProfileReady().then(setProtonReady).catch(()=>setProtonReady(false))
            }}/>
            <label htmlFor="proton-profile" className="field-label">{protonReady ? "Replace Proton VPN profile" : "Proton VPN profile"}</label>
            {protonReady && <p className="hint">Profile installed. Import another file to change servers.</p>}
            <p className="hint">In your Proton VPN account, open Downloads → WireGuard configuration. Generate a full-tunnel profile and choose its .conf file here.</p>
            <input id="proton-profile" type="file" accept=".conf,text/plain,application/octet-stream" disabled={importing}
              onChange={e=>{const file=e.target.files?.[0]; e.target.value=""; if(file) void importProton(file);}}/>
            <p className="hint">Your private key stays in a local file.</p>
            {selected === "proton" && <button className="btn btn-quiet" disabled={importing} onClick={()=>selectRoute("chain",["aether","proton"])}>Use Aether → Proton VPN</button>}
          </div>}
          {profileError && <p className="field-error" role="alert">{profileError}</p>}
          {(includes("psiphon") || selected === "auto") && <Psiphon settings={draft} patch={onPatch}/>}
          {includes("psiphon") && (
            <div className="form-field">
              <button className="btn btn-quiet" onClick={async()=>{
                try {await native("default_psiphon");setProfileReady(true);selectRoute(selected,order,"psiphon");}
                catch(e){setProfileError(String(e))}
              }}>Use built-in list and back up custom profile</button>
              {profileReady && !profileSetup ? (
                <button type="button" className="btn btn-quiet" onClick={() => setProfileSetup(true)}>
                  Use a custom Psiphon profile
                </button>
              ) : (
                <>
                  <label className="field-label" htmlFor="psiphon-profile">Provider profile (JSON)</label>
                  <input type="file" accept=".json,application/json" aria-label="Choose a provider JSON file"
                    onChange={async e=>{const file=e.target.files?.[0]; if(file && file.size<=2097152) setProviderConfig(await file.text());}}/>
                  <textarea id="psiphon-profile" className="input mono" rows={4} spellCheck={false}
                    autoComplete="off" value={providerConfig} onChange={(event) => setProviderConfig(event.target.value)} />
                  <label className="field-label" htmlFor="psiphon-servers">Embedded server list (optional)</label>
                  <textarea id="psiphon-servers" className="input mono" rows={3} spellCheck={false}
                    autoComplete="off" value={serverList} onChange={(event) => setServerList(event.target.value)} />
                  <p className="hint">Use configuration and server entries from a provider you trust. They are stored on this device.</p>
                  <button type="button" className="btn btn-primary" disabled={importing || !providerConfig.trim()}
                    onClick={() => void importProfile()}>
                    {importing ? "Importing…" : selected === "chain" ? "Import Psiphon profile" : "Import and use Psiphon"}
                  </button>

                </>
              )}
            </div>
          )}

          {selected === "aether" && (
            <>
              <div className="form-field">
                <span className="field-label">{t("engine.mode")}</span>
                <Segmented
                  value={draft.aether_mode}
                  onChange={(aether_mode) => onPatch({ aether_mode })}
                  options={[
                    { value: "aether", label: t("engine.mode.aether") },
                    { value: "aether-tor", label: t("engine.mode.aether-tor") },
                    { value: "tor-aether", label: t("engine.mode.tor-aether") },
                  ]}
                />
                <p className="hint">
                  {t(`engine.mode.${draft.aether_mode}.desc`)}
                </p>
              </div>

              <div className="form-field">
                <span className="field-label">{t("engine.protocol")}</span>
                <Segmented
                  value={draft.aether_protocol}
                  onChange={(aether_protocol) =>
                    onPatch({ aether_protocol })
                  }
                  options={[
                    { value: "masque", label: t("engine.protocol.masque") },
                    { value: "wg", label: t("engine.protocol.wg") },
                    { value: "gool", label: t("engine.protocol.gool") },
                    { value: "mim", label: t("engine.protocol.mim") },
                  ]}
                />
                <p className="hint">{t("engine.protocol.desc")}</p>
              </div>

              <div className="tun-grid">
                <div className="form-field">
                  <span className="field-label">{t("engine.scan")}</span>
                  <select
                    className="input"
                    value={draft.aether_scan}
                    aria-label={t("engine.scan")}
                    onChange={(event) =>
                      onPatch({
                        aether_scan: event.target
                          .value as Settings["aether_scan"],
                      })
                    }
                  >
                    {(
                      [
                        "turbo",
                        "balanced",
                        "thorough",
                        "verified",
                        "ironclad",
                      ] as const
                    ).map((scan) => (
                      <option key={scan} value={scan}>
                        {t(`engine.scan.${scan}`)}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="form-field">
                  <span className="field-label">{t("engine.ip")}</span>
                  <select
                    className="input"
                    value={draft.aether_ip}
                    aria-label={t("engine.ip")}
                    onChange={(event) =>
                      onPatch({
                        aether_ip: event.target.value as Settings["aether_ip"],
                      })
                    }
                  >
                    {(["v4", "v6", "dual"] as const).map((ip) => (
                      <option key={ip} value={ip}>
                        {t(`engine.ip.${ip}`)}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="form-field">
                  <span className="field-label">{t("engine.noize")}</span>
                  <select
                    className="input"
                    value={draft.aether_noize}
                    aria-label={t("engine.noize")}
                    onChange={(event) =>
                      onPatch({
                        aether_noize: event.target
                          .value as Settings["aether_noize"],
                      })
                    }
                  >
                    {(
                      [
                        "default",
                        "off",
                        "light",
                        "firewall",
                        "balanced",
                        "gfw",
                        "aggressive",
                      ] as const
                    ).map((noize) => (
                      <option key={noize} value={noize}>
                        {t(`engine.noize.${noize}`)}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="form-field">
                  <span className="field-label">{t("engine.peer")}</span>
                  <input
                    type="text"
                    className="input mono"
                    dir="ltr"
                    spellCheck={false}
                    autoComplete="off"
                    placeholder="162.159.192.1:2408"
                    value={draft.aether_peer ?? ""}
                    aria-label={t("engine.peer")}
                    onChange={(event) =>
                      onPatch({ aether_peer: event.target.value || null })
                    }
                  />
                  <p className="hint">{t("engine.peer.desc")}</p>
                </div>
              </div>

              <div className="form-field">
                <span className="field-label">{t("engine.exitLoc")}</span>
                <input
                  type="text"
                  className="input mono"
                  dir="ltr"
                  spellCheck={false}
                  autoComplete="off"
                  placeholder="!IR,RU"
                  value={draft.aether_exit_loc ?? ""}
                  aria-label={t("engine.exitLoc")}
                  onChange={(event) =>
                    onPatch({ aether_exit_loc: event.target.value || null })
                  }
                />
                <p className="hint">{t("engine.exitLoc.desc")}</p>
              </div>

              <div className="form-row">
                <div className="form-label">
                  <span>{t("engine.h2")}</span>
                  <p>{t("engine.h2.desc")}</p>
                </div>
                <Switch
                  checked={draft.aether_h2}
                  label={t("engine.h2")}
                  onChange={(aether_h2) => onPatch({ aether_h2 })}
                />
              </div>

              <div className="form-row">
                <div className="form-label">
                  <span>{t("engine.fragment")}</span>
                  <p>{t("engine.fragment.desc")}</p>
                </div>
                <Switch
                  checked={draft.aether_fragment}
                  label={t("engine.fragment")}
                  onChange={(aether_fragment) => onPatch({ aether_fragment })}
                />
              </div>

              <div className="form-row">
                <div className="form-label">
                  <span>{t("engine.quickReconnect")}</span>
                  <p>{t("engine.quickReconnect.desc")}</p>
                </div>
                <Switch
                  checked={draft.aether_quick_reconnect}
                  label={t("engine.quickReconnect")}
                  onChange={(aether_quick_reconnect) =>
                    onPatch({ aether_quick_reconnect })
                  }
                />
              </div>

              <p className="note">
                <Icon name="info" size={13} />
                {t("engine.bridgesNote")}
              </p>
              <p className="note">
                <Icon name="info" size={13} />
                {t("engine.note.tor")}
              </p>
            </>
          )}
        </section>

        )}
        {panel === 1 && (
        <section className="card form-card">
          <div className="card-head">
            <div>
              <h2>{t("settings.title")}</h2>
              <p>{t("settings.subtitle")}</p>
            </div>
            <span className="card-icon">
              <Icon name="gauge" size={17} />
            </span>
          </div>

          <div className="form-row">
            <div className="form-label">
              <span>{t("settings.lanes")}</span>
              <p>{t("settings.lanes.desc")}</p>
            </div>
            <Stepper
              value={draft.lanes}
              min={1}
              max={16}
              onChange={(lanes) => onPatch({ lanes })}
            />
          </div>

          <div className="form-field">
            <label htmlFor="tor-exit-country" className="field-label">
              {t("settings.exitCountry")}
            </label>
            <input
              id="tor-exit-country"
              className="input mono"
              dir="ltr"
              maxLength={2}
              spellCheck={false}
              autoComplete="off"
              placeholder="auto"
              value={draft.exit_country ?? ""}
              onChange={(event) =>
                onPatch({
                  exit_country:
                    event.target.value
                      .toUpperCase()
                      .replace(/[^A-Z]/g, "")
                      .slice(0, 2) || null,
                })
              }
            />
            <p className="hint">{t("settings.exitCountry.desc")}</p>
          </div>

          <div className="form-field">
            <span className="field-label">{t("settings.mode")}</span>
            <Segmented
              value={draft.connect_mode}
              onChange={(connect_mode) => onPatch({ connect_mode })}
              options={[
                { value: "optimistic", label: t("mode.optimistic") },
                { value: "strict", label: t("mode.strict") },
              ]}
            />
            <p className="hint">
              {t(
                draft.connect_mode === "optimistic"
                  ? "mode.optimistic.desc"
                  : "mode.strict.desc",
              )}
            </p>
          </div>
        </section>
        )}
        {panel === 2 && (
        <section className="card form-card">
          <div className="card-head">
            <div>
              <h2>{t("settings.connection")}</h2>
              <p>{t("settings.connectionDesc")}</p>
            </div>
            <span className="card-icon">
              <Icon name="activity" size={17} />
            </span>
          </div>

          <div className="form-field">
            <div className="field-row">
              <span className="field-label">{t("settings.timeout")}</span>
              <span className="field-value mono">
                {draft.connect_timeout_s} {t("settings.unitSec")}
              </span>
            </div>
            <input
              type="range"
              className="range"
              dir="ltr"
              min={5}
              max={60}
              step={1}
              value={draft.connect_timeout_s}
              aria-label={t("settings.timeout")}
              style={{ "--fill": `${timeoutFill}%` } as CSSProperties}
              onChange={(event) =>
                onPatch({ connect_timeout_s: Number(event.target.value) })
              }
            />
            <p className="hint">{t("settings.timeout.desc")}</p>
          </div>

          <div className="form-row">
            <div className="form-label">
              <span>{t("settings.attempts")}</span>
              <p>{t("settings.attempts.desc")}</p>
            </div>
            <Stepper
              value={draft.connect_attempts}
              min={1}
              max={8}
              onChange={(connect_attempts) => onPatch({ connect_attempts })}
            />
          </div>

          <div className="form-row">
            <div className="form-label">
              <span>{t("settings.prewarm")}</span>
              <p>{t("settings.prewarm.desc")}</p>
            </div>
            <Switch
              checked={draft.prewarm}
              label={t("settings.prewarm")}
              onChange={(prewarm) => onPatch({ prewarm })}
            />
          </div>
        </section>
        )}
        {panel === 3 && (
        <section className="card form-card">
          <div className="card-head">
            <div>
              <h2>{t("settings.frontend")}</h2>
              <p>{t("settings.listen.desc")}</p>
            </div>
            <span className="card-icon">
              <Icon name="globe" size={17} />
            </span>
          </div>

          <div className="form-field">
            <span className="field-label">{t("settings.listen")}</span>
            <input
              type="text"
              className="input mono"
              dir="ltr"
              spellCheck={false}
              autoComplete="off"
              value={draft.socks_listen}
              aria-label={t("settings.listen")}
              onChange={(event) =>
                onPatch({ socks_listen: event.target.value })
              }
            />
            {!listen.ok && (
              <p className="field-error">
                <Icon name="alert" size={13} />
                {t("settings.invalidListen")}
              </p>
            )}
            {listen.ok && !listen.loopback && (
              <p className={draft.backend === "aether" || draft.backend === "psiphon" ? "field-error" : "field-warn"}>
                <Icon name="alert" size={13} />
                {t(
                  draft.backend === "aether" || draft.backend === "psiphon"
                    ? "engine.loopbackRequired"
                    : "settings.nonLoopback",
                )}
              </p>
            )}
          </div>

          <div className="form-row">
            <div className="form-label">
              <span>{t("settings.logTargets")}</span>
              <p>{t("settings.logTargets.desc")}</p>
            </div>
            <Switch
              checked={draft.log_targets}
              label={t("settings.logTargets")}
              onChange={(log_targets) => onPatch({ log_targets })}
            />
          </div>

          <p className="note">
            <Icon name="lock" size={13} />
            {t("settings.passwordNote")}
          </p>
        </section>
        )}
        {panel === 4 && (
        <section className="card form-card">
          <div className="card-head">
            <div>
              <h2>{t("settings.system")}</h2>
              <p>{t("settings.configPathDesc")}</p>
            </div>
            <span className="card-icon">
              <Icon name="terminal" size={17} />
            </span>
          </div>

          <div className="path-row">
            <div>
              <span className="field-label">{t("settings.configPath")}</span>
              <code className="path-value">{data.config_path}</code>
            </div>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={onOpenConfig}
              hidden={data.mobile}
            >
              <Icon name="external" size={14} />
              {t("action.openConfig")}
            </button>
          </div>

          {!data.mobile && (
            <div className="path-row">
              <div>
                <span className="field-label">{t("settings.binary")}</span>
                <code className="path-value">
                  {data.binary_path ?? "—"}
                </code>
                <p className="hint">{t("settings.binaryDesc")}</p>
              </div>
              {data.binary_path ? (
                <CopyButton
                  value={data.binary_path}
                  label={t("action.copy")}
                  onResult={onCopied}
                />
              ) : (
                <Badge tone="bad">{t("settings.binaryMissing")}</Badge>
              )}
            </div>
          )}
        </section>

        )}
        {panel === 5 && !data.mobile && (
        <section className="card form-card tun-card">
          <div className="card-head">
            <div>
              <h2>{t("tun.title")}</h2>
              <p>{windows ? "Route every app on this PC through the VPN (sing-box / Wintun), not only proxy-aware ones." : t("tun.subtitle")}</p>
            </div>
            <span className="card-icon">
              <Icon name="route" size={17} />
            </span>
          </div>

          <div className="tun-grid">
            <div className="form-row">
              <div className="form-label">
                <span>{t("tun.enable")}</span>
                <p>{windows ? "Requires running Duru VPN as administrator. Without System Tunnel, only apps using the local proxy are covered." : t("tun.enable.desc")}</p>
              </div>
              <Switch
                checked={draft.tun_enabled}
                label={t("tun.enable")}
                onChange={(tun_enabled) => onPatch({ tun_enabled })}
              />
            </div>

            <div className="form-row">
              <div className="form-label">
                <span>{t("tun.killSwitch")}</span>
                <p>{windows ? "Block traffic outside the System Tunnel while it is up, including during route failures." : t("tun.killSwitch.desc")}</p>
              </div>
              <Switch
                checked={draft.tun_kill_switch}
                label={t("tun.killSwitch")}
                disabled={!draft.tun_enabled}
                onChange={(tun_kill_switch) => onPatch({ tun_kill_switch })}
              />
            </div>
          </div>

          {windows && !draft.tun_enabled && (
            <p className="hint">Local proxy mode: set your browser or app to SOCKS5 at {draft.socks_listen} and enable proxy DNS in the browser. Other traffic stays direct.</p>
          )}
          {draft.tun_enabled && tunCapError && (
            <p className="field-error">
              <Icon name="alert" size={13} />
              {windows ? "System Tunnel did not start. Run Duru VPN as administrator, then reconnect." : t("tun.failed")}
            </p>
          )}
        </section>
        )}

        {panel === 7 && draft.bypass_enabled && (data.mobile && websites ?
          <ServiceList draft={draft} patch={onPatch} lockdown={data.lockdown} /> : data.mobile ? (
          <AppBypassPanel
            apps={draft.bypass_apps}
            mode={draft.bypass_mode}
            onApps={(bypass_apps) => onPatch({ bypass_apps })}
            onMode={(bypass_mode) => onPatch({ bypass_mode })}
          />
        ) : (<>
          <section className="card form-card bypass-card">
            <div className="card-head">
              <div>
                <h2>Network Bypass</h2>
                <p>Keep local networks and chosen IP ranges outside the System Tunnel.</p>
              </div>
              <span className="card-icon">
                <Icon name="route" size={17} />
              </span>
            </div>
            <div className="form-row">
              <div className="form-label">
                <span>Bypass local networks</span>
                <p>Reach printers, routers and LAN devices directly.</p>
              </div>
              <Switch
                label="Bypass local networks"
                checked={draft.bypass_lan}
                onChange={(bypass_lan) => onPatch({ bypass_lan })}
              />
            </div>
            <div className="form-field">
              <label htmlFor="cidrs" className="field-label">
                IP addresses or CIDRs · one per line
              </label>
              <textarea
                className="input mono"
                rows={6}
                id="cidrs"
                placeholder="192.168.10.0/24"
                spellCheck={false}
                value={draft.bypass.join("\n")}
                onChange={(e) => onPatch({ bypass: e.target.value.split("\n") })}
                onBlur={(e) =>
                  onPatch({
                    bypass: [
                      ...new Set(
                        e.target.value
                          .split("\n")
                          .map((value) => value.trim())
                          .filter(Boolean),
                      ),
                    ],
                  })
                }
              />
              <p className="hint">
                Applies when System Tunnel is enabled. Private ranges are
                controlled by the switch above.
              </p>
            </div>
          </section>
          <ProcessBypassPanel
            processes={draft.bypass_processes ?? []}
            platform={data.platform}
            onProcesses={(bypass_processes) => onPatch({ bypass_processes })}
          />
        </>))}
        {panel === 6 && (
        <section className="card form-card bridges-card">
          <div className="card-head">
            <div>
              <h2>{t("bridges.title")}</h2>
              <p>{t("bridges.subtitle")}</p>
            </div>
            <span className="card-icon">
              <Icon name="globe" size={17} />
            </span>
          </div>

          <div className="bridge-summary" aria-live="polite">
            <div><strong>{bridgeReport ? entries.length : "—"}</strong>Total bridges</div>
            <div><strong>{bridgeReport ? healthy : "—"}</strong>Verified · 24h</div>
            <div><strong>{bridgeReport?.fresh ?? "—"}</strong>From feeds</div>
          </div>
          <div className="tun-grid">
            <div className="form-row">
              <div className="form-label">
                <span>{t("bridges.enable")}</span>
                <p>{t("bridges.enable.desc")}</p>
              </div>
              <Switch
                checked={draft.bridges_enabled}
                label={t("bridges.enable")}
                onChange={(bridges_enabled) => onPatch({ bridges_enabled })}
              />
            </div>

            <div className="form-row">
              <div className="form-label">
                <span>{t("bridges.includeBuiltin")}</span>
                <p>{t("bridges.includeBuiltin.desc")}</p>
              </div>
              <Switch
                checked={draft.bridges_include_builtin}
                label={t("bridges.includeBuiltin")}
                onChange={(bridges_include_builtin) =>
                  onPatch({ bridges_include_builtin })
                }
              />
            </div>
          </div>

          {draft.bridges_enabled && (
              <div className="form-field">
                <span className="field-label">{t("bridges.mode")}</span>
                <Segmented
                  value={draft.bridges_mode}
                  onChange={(bridges_mode) => onPatch({ bridges_mode })}
                  options={[
                    { value: "auto", label: t("bridges.mode.auto") },
                    { value: "manual", label: t("bridges.mode.manual") },
                  ]}
                />
                <p className="hint">
                  {t(
                    draft.bridges_mode === "auto"
                      ? "bridges.mode.auto.desc"
                      : "bridges.mode.manual.desc",
                  )}
                </p>
                {draft.bridges_mode === "manual" &&
                  !draft.bridges_selected && (
                    <p className="field-warn">
                      <Icon name="alert" size={13} />
                      {t("bridges.needSelect")}
                    </p>
                  )}
              </div>
          )}

              <div className="feed-settings">
                <span className="field-label">{t("bridges.fresh")}</span>
                <p className="hint">{t("bridges.fresh.desc")}</p>
                <div className="tun-grid">
                  <div className="form-row">
                    <div className="form-label">
                      <span>{t("bridges.autoUpdate")}</span>
                      <p>{t("bridges.autoUpdate.desc")}</p>
                    </div>
                    <Switch
                      checked={draft.bridges_auto_update}
                      label={t("bridges.autoUpdate")}
                      onChange={(bridges_auto_update) =>
                        onPatch({ bridges_auto_update })
                      }
                    />
                  </div>
                  <div className="form-row">
                    <div className="form-label">
                      <span>{t("bridges.monitor")}</span>
                      <p>{t("bridges.monitor.desc")}</p>
                    </div>
                    <Switch
                      checked={draft.bridges_monitor}
                      label={t("bridges.monitor")}
                      onChange={(bridges_monitor) => onPatch({ bridges_monitor })}
                    />
                  </div>
                  <div className="form-row">
                    <div className="form-label">
                      <span>{t("bridges.fetchRelays")}</span>
                      <p>{t("bridges.fetchRelays.desc")}</p>
                    </div>
                    <Switch
                      checked={draft.bridges_fetch_relays}
                      label={t("bridges.fetchRelays")}
                      onChange={(bridges_fetch_relays) =>
                        onPatch({ bridges_fetch_relays })
                      }
                    />
                  </div>
                  <div className="form-field">
                    <div className="field-row">
                      <span className="field-label">
                        {t("bridges.updateInterval")}
                      </span>
                      <span className="field-value mono">
                        {Math.round(draft.bridges_update_interval_s / 3600)} h
                      </span>
                    </div>
                    <Stepper
                      value={Math.round(draft.bridges_update_interval_s / 3600)}
                      min={1}
                      max={168}
                      onChange={(hours) =>
                        onPatch({ bridges_update_interval_s: hours * 3600 })
                      }
                    />
                  </div>
                  <div className="form-field">
                    <div className="field-row">
                      <span className="field-label">
                        {t("bridges.monitorInterval")}
                      </span>
                      <span className="field-value mono">
                        {Math.round(draft.bridges_monitor_interval_s / 60)} m
                      </span>
                    </div>
                    <Stepper
                      value={Math.round(draft.bridges_monitor_interval_s / 60)}
                      min={1}
                      max={240}
                      onChange={(minutes) =>
                        onPatch({ bridges_monitor_interval_s: minutes * 60 })
                      }
                    />
                  </div>
                  <div className="form-field">
                    <div className="field-row">
                      <span className="field-label">{t("bridges.maxFresh")}</span>
                      <span className="field-value mono">
                        {draft.bridges_max_fresh}
                      </span>
                    </div>
                    <Stepper
                      value={draft.bridges_max_fresh}
                      min={4}
                      max={64}
                      step={4}
                      onChange={(bridges_max_fresh) =>
                        onPatch({ bridges_max_fresh })
                      }
                    />
                  </div>
                  <div className="form-field">
                    <div className="field-row">
                      <span className="field-label">{t("bridges.topN")}</span>
                      <span className="field-value mono">{draft.bridges_top_n}</span>
                    </div>
                    <Stepper
                      value={draft.bridges_top_n}
                      min={1}
                      max={6}
                      onChange={(bridges_top_n) => onPatch({ bridges_top_n })}
                    />
                  </div>
                  <div className="form-field">
                    <div className="field-row">
                      <span className="field-label">
                        {t("bridges.startupProbeLimit")}
                      </span>
                      <span className="field-value mono">
                        {draft.bridges_startup_probe_limit}
                      </span>
                    </div>
                    <Stepper
                      value={draft.bridges_startup_probe_limit}
                      min={0}
                      max={12}
                      onChange={(bridges_startup_probe_limit) =>
                        onPatch({ bridges_startup_probe_limit })
                      }
                    />
                  </div>
                  <div className="form-field">
                    <span className="field-label">{t("bridges.fetchCountry")}</span>
                    <input
                      type="text"
                      className="input mono"
                      dir="ltr"
                      spellCheck={false}
                      autoComplete="off"
                      placeholder="auto"
                      value={draft.bridges_fetch_country ?? ""}
                      aria-label={t("bridges.fetchCountry")}
                      onChange={(event) =>
                        onPatch({
                          bridges_fetch_country:
                            event.target.value.trim() || null,
                        })
                      }
                    />
                    <p className="hint">{t("bridges.fetchCountry.desc")}</p>
                  </div>
                </div>
              </div>

              <div className="feed-status" data-error={Boolean(bridgeReport?.feed_error)}>
                <Icon name="globe" size={14} />
                <div>
                  <span>
                    {bridgeReport?.feed_at
                      ? t("bridges.feedStatus", {
                          count: bridgeReport.fresh,
                          source: bridgeReport.feed_source || "network",
                          country: bridgeReport.feed_country
                            ? ` (${bridgeReport.feed_country})`
                            : "",
                          age: ageMinutes(bridgeReport.feed_at),
                        })
                      : t("bridges.feedNever")}
                  </span>
                  {bridgeReport?.monitor && (
                    <small>
                      {t("bridges.monitorStatus", {
                        minutes: Math.round(
                          bridgeReport.monitor_interval_s / 60,
                        ),
                        age: ageMinutes(
                          bridgeReport.monitor_at || bridgeReport.feed_at,
                        ),
                        rounds: bridgeReport.monitor_rounds,
                      })}
                    </small>
                  )}
                  {bridgeReport?.feed_error && (
                    <small>
                      {t("bridges.feedError", {
                        error: bridgeReport.feed_error,
                      })}
                    </small>
                  )}
                  {feedNotice && <small>{feedNotice}</small>}
                </div>
              </div>

              <div className="bridge-toolbar">
                <span className="field-label">{t("bridges.title")}</span>
                <div className="bridge-toolbar-actions">
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => void updateList()}
                    disabled={updating || probing || dirty || busy === "save"}
                  >
                    {updating ? (
                      <>
                        <Spinner size={14} />
                        {t("bridges.updating")}
                      </>
                    ) : (
                      <>
                        <Icon name="globe" size={14} />
                        {t("bridges.updateNow")}
                      </>
                    )}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => void runProbe()}
                    disabled={probing || updating || dirty || busy === "save"}
                  >
                    {probing ? (
                      <>
                        <Spinner size={14} />
                        {t("bridges.probing")}
                      </>
                    ) : (
                      <>
                        <Icon name="activity" size={14} />
                        {t("bridges.probe")}
                      </>
                    )}
                  </button>
                </div>
              </div>

              {(probeError || readError) && (
                <p className="field-error">
                  <Icon name="alert" size={13} />
                  {probeError || readError}
                </p>
              )}
              {probeDone && !probeError && (
                <p className="hint">{t("bridges.probeDone")}</p>
              )}

              <div className="bridge-filter">
                <input type="search" className="input" placeholder="Search bridges"
                  aria-label="Search bridges" value={query} onChange={event => setQuery(event.target.value)} />
                <select className="input" aria-label="Bridge health" value={scope}
                  onChange={event => setScope(event.target.value)}>
                  <option value="all">All ({entries.length})</option>
                  <option value="verified">Verified · 24h</option>
                  <option value="new">Untested</option>
                  <option value="failed">Unavailable</option>
                </select>
              </div>
              <div
                className="bridge-list"
                role="radiogroup"
                aria-label={t("bridges.title")}
              >
                {matching.map((entry) => {
                  const selected =
                    draft.bridges_enabled && draft.bridges_mode === "manual" &&
                    draft.bridges_selected === entry.line;
                  const autoChosen =
                    draft.bridges_mode === "auto" && entry.chosen;
                  return (
                    <button
                      key={entry.line}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      disabled={!entry.available}
                      className="bridge-row"
                      data-selected={selected || undefined}
                      data-chosen={autoChosen || undefined}
                      onClick={() => onPatch({
                        bridges_enabled: true,
                        bridges_selected: entry.line,
                        bridges_mode: "manual",
                      })}
                    >
                      <span className="bridge-radio" aria-hidden="true"><span className="bridge-dot" /></span>
                      <span className="bridge-main">
                        <span className="bridge-top">
                          <Badge
                            tone={
                              entry.transport === "direct"
                                ? "neutral"
                                : "accent"
                            }
                          >
                            {entry.transport}
                          </Badge>
                          <code className="bridge-address">
                            {entry.address || "—"}
                          </code>
                          <span className="bridge-source">
                            {entry.source === "fresh" && entry.provider
                              ? ({bridgedb: "BridgeDB", onionoo: "Onionoo relay", builtin: "Moat built-in"}[entry.provider] ?? entry.provider)
                              : t(
                              entry.source === "builtin"
                                ? "bridges.builtin"
                                : entry.source === "fresh"
                                  ? "bridges.source.fresh"
                                  : "bridges.custom",
                            )}
                          </span>
                          {(autoChosen || selected) && (
                            <Badge tone="good">{selected ? "Pinned" : "Auto pick"}</Badge>
                          )}
                        </span>
                        <span
                          className="bridge-meta"
                          data-state={
                            !entry.available
                              ? "bad"
                              : entry.last_ok === true
                                ? "ok"
                                : entry.last_ok === false
                                  ? "bad"
                                  : "idle"
                          }
                        >
                          {bridgeStatus(entry)}
                        </span>
                        {!!entry.attempts && (
                          <span className="bridge-history">
                            {entry.successes}/{entry.attempts} successful · {ageMinutes(entry.probed_at)}m ago
                          </span>
                        )}
                      </span>
                    </button>
                  );
                })}
                {!matching.length && (
                  <p className="hint">{!bridgeReport ? readError ? "Report unavailable" : "Loading bridges…"
                    : entries.length ? "No matching bridges" : t("bridges.empty")}</p>
                )}
              </div>

              <div className="form-field">
                <span className="field-label">{t("bridges.customLines")}</span>
                <textarea
                  className="input mono bridge-lines"
                  dir="ltr"
                  rows={3}
                  spellCheck={false}
                  autoComplete="off"
                  value={draft.bridge_lines.join("\n")}
                  aria-label={t("bridges.customLines")}
                  placeholder="Bridge obfs4 192.0.2.1:443 FINGERPRINT cert=... iat-mode=0"
                  onChange={(event) =>
                    onPatch({
                      bridge_lines: event.target.value.split("\n"),
                    })
                  }
                />
                <p className="hint">{t("bridges.customLines.desc")}</p>
              </div>
        </section>
        )}
      </div>
    </div>
  );
}
