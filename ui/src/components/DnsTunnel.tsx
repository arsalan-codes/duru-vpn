import { useEffect, useState } from "react";
import { backend } from "../bridge";
import { exportDnsLink, parseDnsLink } from "../dnslinks";
import { copyText, errorText } from "../format";
import { tr } from "../i18n";
import type { Settings, VerifiedResolver, VerifiedResolvers } from "../types";
import { dnsProviderLabel } from "../uiux";

/** Format one verified resolver for the active provider's resolver field. */
function resolverFieldValue(
  provider: Settings["dns_provider"],
  row: VerifiedResolver,
): string {
  const port = row.port || 53;
  const host = row.ip.includes(":") ? `[${row.ip}]` : row.ip;
  if (provider === "dnstt" || provider === "vaydns") {
    return `udp://${host}:${port}`;
  }
  return port === 53 ? host : `${host}:${port}`;
}

/**
 * DNS tunnel settings for last-resort networks where only DNS works.
 * Each provider sidecar exposes a loopback SOCKS5 proxy; Duru supervises it
 * like the other sidecar engines and keeps the public SOCKS/TUN plumbing.
 */
export function DnsTunnel({
  settings: s,
  patch,
}: {
  settings: Settings;
  patch: (value: Partial<Settings>) => void;
}) {
  const provider = s.dns_provider;
  const needsKey = provider === "masterdns" || provider === "stormdns";
  const hexKey = provider === "dnstt" || provider === "vaydns";
  const singleResolver = provider === "dnstt";
  const [link, setLink] = useState("");
  const [linkNote, setLinkNote] = useState("");
  const [linkError, setLinkError] = useState("");
  const [verified, setVerified] = useState<VerifiedResolvers | null>(null);
  const [resolverError, setResolverError] = useState("");
  const [resolverNote, setResolverNote] = useState("");
  const [loadingResolvers, setLoadingResolvers] = useState(false);
  const [showAllResolvers, setShowAllResolvers] = useState(false);

  async function loadResolvers(force: boolean) {
    setLoadingResolvers(true);
    setResolverError("");
    try {
      setVerified(await backend.verifiedResolvers(force));
    } catch (error) {
      setResolverError(errorText(error));
    } finally {
      setLoadingResolvers(false);
    }
  }

  useEffect(() => {
    void loadResolvers(false);
  }, []);

  function importLink() {
    try {
      const result = parseDnsLink(link);
      const soar = result.provider === "soar";
      patch({
        dns_provider: result.provider,
        dns_domain: result.domain,
        dns_resolvers: result.resolvers ?? "",
        dns_pubkey: result.pubkey ?? "",
        dns_key: result.key ?? "",
        dns_encryption: result.encryption ?? "chacha20",
        dns_transport: soar ? (result.transport ?? "auto") : "auto",
        dns_discovery: soar ? (result.discovery ?? false) : false,
        dns_country: soar ? (result.country ?? null) : null,
      });
      const imported = tr("Imported {provider} profile for {domain}.", {
        provider: dnsProviderLabel(result.provider),
        domain: result.domain,
      });
      const notes = result.warnings.length
        ? ` ${tr("Notes: {notes}", { notes: result.warnings.join(" ") })}`
        : "";
      setLinkError("");
      setLinkNote(`${imported}${notes}`);
      setLink("");
    } catch (error) {
      setLinkNote("");
      setLinkError(
        tr("Could not import the link: {error}", { error: errorText(error) }),
      );
    }
  }

  async function copyLink() {
    try {
      const ok = await copyText(exportDnsLink(s));
      if (!ok) throw new Error(tr("Clipboard is unavailable"));
      setLinkError("");
      setLinkNote(tr("Config link copied."));
    } catch (error) {
      setLinkNote("");
      setLinkError(
        tr("Could not copy the config link: {error}", { error: errorText(error) }),
      );
    }
  }

  const rows = verified?.verified ?? [];
  const visibleRows = showAllResolvers ? rows : rows.slice(0, 12);
  const fastestCount = provider === "dnstt" ? 1 : 5;

  function useResolver(row: VerifiedResolver) {
    patch({ dns_resolvers: resolverFieldValue(provider, row) });
    setResolverNote(
      tr("Used verified resolver {ip}.", { ip: row.ip }),
    );
  }

  function useFastest() {
    const chosen = rows.slice(0, fastestCount);
    if (chosen.length === 0) return;
    patch({
      dns_resolvers: chosen
        .map((row) => resolverFieldValue(provider, row))
        .join("\n"),
    });
    setResolverNote(
      tr("Applied {n} verified resolvers.", { n: chosen.length }),
    );
  }

  const updatedDate = verified?.generated_at ? new Date(verified.generated_at) : null;
  const updatedText = updatedDate && !Number.isNaN(updatedDate.getTime())
    ? updatedDate.toLocaleString()
    : verified?.generated_at ?? "";

  return (
    <section className="psi" aria-label={tr("DNS tunnel settings")}>
      <h3>{tr("DNS tunnel settings")}</h3>
      <div className="form-field">
        <label className="field-label" htmlFor="dns-link">
          {tr("Profile link")}
        </label>
        <input
          id="dns-link"
          className="input mono"
          value={link}
          placeholder="soar://..."
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setLink(event.target.value)}
        />
        <p className="hint">
          {tr("Paste a soar://, masterdns://, stormdns://, cottendns://, dnst://, dnstt://, vaydns://, noizdns:// or slipnet:// profile link.")}
        </p>
        <div className="dns-actions">
          <button
            type="button"
            className="btn btn-quiet"
            onClick={importLink}
            disabled={!link.trim()}
          >
            {tr("Import link")}
          </button>
          <button type="button" className="btn btn-quiet" onClick={() => void copyLink()}>
            {tr("Copy config link")}
          </button>
        </div>
        {linkNote && (
          <p className="hint" role="status">
            {linkNote}
          </p>
        )}
        {linkError && (
          <p className="hint" role="alert">
            {linkError}
          </p>
        )}
      </div>
      <div className="form-field">
        <label className="field-label" htmlFor="dns-provider">
          {tr("DNS tunnel provider")}
        </label>
        <select
          id="dns-provider"
          className="input"
          value={provider}
          onChange={(event) =>
            patch({ dns_provider: event.target.value as Settings["dns_provider"] })
          }
        >
          <option value="masterdns">MasterDNS</option>
          <option value="stormdns">StormDNS</option>
          <option value="dnstt">DNSTT</option>
          <option value="vaydns">VayDNS</option>
          <option value="soar">Soar</option>
        </select>
      </div>
      <div className="form-field">
        <label className="field-label" htmlFor="dns-domain">
          {tr("Tunnel domain")}
        </label>
        <input
          id="dns-domain"
          className="input mono"
          value={s.dns_domain}
          placeholder="t.example.com"
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => patch({ dns_domain: event.target.value })}
        />
        <p className="hint">
          {tr("The delegated tunnel zone, for example t.example.com; it must match the tunnel server.")}
        </p>
      </div>
      {needsKey && (
        <>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-encryption">
              {tr("Encryption")}
            </label>
            <select
              id="dns-encryption"
              className="input"
              value={s.dns_encryption}
              onChange={(event) =>
                patch({ dns_encryption: event.target.value as Settings["dns_encryption"] })
              }
            >
              <option value="chacha20">ChaCha20</option>
              <option value="aes-256-gcm">AES-256-GCM</option>
              <option value="aes-192-gcm">AES-192-GCM</option>
              <option value="aes-128-gcm">AES-128-GCM</option>
              <option value="xor">XOR</option>
              <option value="none">{tr("None")}</option>
            </select>
          </div>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-key">
              {tr("Encryption key")}
            </label>
            <input
              id="dns-key"
              className="input mono"
              type="password"
              value={s.dns_key}
              autoComplete="off"
              spellCheck={false}
              onChange={(event) => patch({ dns_key: event.target.value })}
            />
            <p className="hint">{tr("The shared key must match the server's encryption key.")}</p>
          </div>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-resolvers">
              {tr("Resolvers")}
            </label>
            <textarea
              id="dns-resolvers"
              className="input mono"
              rows={3}
              value={s.dns_resolvers}
              placeholder={"8.8.8.8\n1.1.1.1:53"}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => patch({ dns_resolvers: event.target.value })}
            />
            <p className="hint">
              {tr("One resolver per line (IP, IP:port, or CIDR). MasterDNS balances across all of them.")}
            </p>
          </div>
        </>
      )}
      {hexKey && (
        <>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-pubkey">
              {tr("Public key")}
            </label>
            <input
              id="dns-pubkey"
              className="input mono"
              value={s.dns_pubkey}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => patch({ dns_pubkey: event.target.value })}
            />
            <p className="hint">{tr("64 hex characters from server.pub.")}</p>
          </div>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-resolvers">
              {tr("Resolver list")}
            </label>
            <textarea
              id="dns-resolvers"
              className="input mono"
              rows={3}
              value={s.dns_resolvers}
              placeholder={
                singleResolver
                  ? "doh://https://dns.google/dns-query"
                  : "udp://8.8.8.8:53\ndot://dns.google:853\ndoh://https://dns.google/dns-query"
              }
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => patch({ dns_resolvers: event.target.value })}
            />
            <p className="hint">
              {singleResolver
                ? tr("Exactly one resolver: udp://IP:port, dot://host[:port], or doh://https://URL.")
                : tr("One or more resolvers (udp://, tcp://, dot://, or doh://https://URL), one per line.")}
            </p>
          </div>
        </>
      )}
      {provider === "soar" && (
        <>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-pubkey">
              {tr("Public key")}
            </label>
            <input
              id="dns-pubkey"
              className="input mono"
              value={s.dns_pubkey}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => patch({ dns_pubkey: event.target.value })}
            />
            <p className="hint">
              {tr("Base64 Ed25519 server public key from soar-server pubkey.")}
            </p>
          </div>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-resolvers">
              {tr("Resolvers")}
            </label>
            <textarea
              id="dns-resolvers"
              className="input mono"
              rows={3}
              value={s.dns_resolvers}
              placeholder={"8.8.8.8\n1.1.1.1:53"}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => patch({ dns_resolvers: event.target.value })}
            />
            <p className="hint">
              {tr("Soar resolvers (optional when discovery is on): IP or IP:port, one per line.")}
            </p>
          </div>
          <label className="line">
            <input
              type="checkbox"
              checked={s.dns_discovery}
              onChange={(event) => patch({ dns_discovery: event.target.checked })}
            />
            <span>{tr("Discover working resolvers automatically")}</span>
          </label>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-country">
              {tr("Discovery country (optional)")}
            </label>
            <input
              id="dns-country"
              className="input"
              value={s.dns_country ?? ""}
              placeholder="IR"
              maxLength={2}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) =>
                patch({ dns_country: event.target.value.trim() || null })
              }
            />
            <p className="hint">{tr("Two-letter country code for discovery, such as IR (optional).")}</p>
          </div>
          <div className="form-field">
            <label className="field-label" htmlFor="dns-transport">
              {tr("TCP DNS mode")}
            </label>
            <select
              id="dns-transport"
              className="input"
              value={s.dns_transport}
              onChange={(event) =>
                patch({ dns_transport: event.target.value as Settings["dns_transport"] })
              }
            >
              <option value="auto">{tr("Auto")}</option>
              <option value="on">{tr("On")}</option>
              <option value="only">{tr("Only")}</option>
              <option value="off">{tr("Off")}</option>
            </select>
          </div>
        </>
      )}
      <div className="form-field">
        <h4>{tr("Verified public resolvers")}</h4>
        <p className="hint">
          {tr("Tested over DNS and refreshed every two hours. Use one resolver or apply the fastest set; these replace the resolver field above.")}
        </p>
        <div className="dns-actions">
          <button
            type="button"
            className="btn btn-quiet"
            onClick={() => void loadResolvers(true)}
            disabled={loadingResolvers}
          >
            {loadingResolvers ? tr("Refreshing...") : tr("Refresh")}
          </button>
          <button
            type="button"
            className="btn btn-quiet"
            onClick={useFastest}
            disabled={rows.length === 0}
          >
            {fastestCount === 1
              ? tr("Use fastest resolver")
              : tr("Use fastest {n} resolvers", { n: fastestCount })}
          </button>
        </div>
        {resolverNote && (
          <p className="hint" role="status">
            {resolverNote}
          </p>
        )}
        {resolverError && (
          <p className="hint" role="alert">
            {tr("Could not load verified resolvers: {error}", { error: resolverError })}
          </p>
        )}
        {!verified && loadingResolvers && (
          <p className="hint">{tr("Loading verified resolvers...")}</p>
        )}
        {verified && rows.length === 0 && (
          <p className="hint">{tr("No verified resolvers are available yet.")}</p>
        )}
        {verified && rows.length > 0 && (
          <>
            <p className="hint">
              {tr("{n} resolvers verified", { n: rows.length })}
              {updatedText ? ` · ${tr("Updated {time}", { time: updatedText })}` : ""}
            </p>
            {verified.seed && (
              <p className="hint">
                {tr("Seed snapshot; waiting for the first scheduled refresh.")}
              </p>
            )}
            <ul className="dns-resolvers">
              {visibleRows.map((row) => (
                <li key={`${row.ip}:${row.port}`} className="dns-resolver-row">
                  <span className="mono">{row.ip}</span>
                  <span className="dns-resolver-meta">
                    {row.country ? `${row.country} · ` : ""}
                    {row.latency_ms} ms
                  </span>
                  <button
                    type="button"
                    className="btn btn-quiet"
                    aria-label={tr("Use resolver {ip}", { ip: row.ip })}
                    onClick={() => useResolver(row)}
                  >
                    {tr("Use")}
                  </button>
                </li>
              ))}
            </ul>
            {rows.length > 12 && (
              <button
                type="button"
                className="btn btn-quiet"
                aria-expanded={showAllResolvers}
                onClick={() => setShowAllResolvers((value) => !value)}
              >
                {showAllResolvers
                  ? tr("Show fewer resolvers")
                  : tr("Show all {n} resolvers", { n: rows.length })}
              </button>
            )}
          </>
        )}
      </div>
      <p className="hint">
        {tr("MasterDNS and StormDNS include a SOCKS5 proxy. DNSTT and VayDNS need the server's upstream target to be a SOCKS5 proxy on the server side; Soar dials destinations through its own SOCKS5 listener.")}
      </p>
      <p className="hint">
        {tr("DNS tunnels are a last resort with low speed. On Linux use Local proxy mode.")}
      </p>
    </section>
  );
}
