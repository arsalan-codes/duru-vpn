import { tr } from "../i18n";
import type { Settings } from "../types";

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
  return (
    <section className="psi" aria-label={tr("DNS tunnel settings")}>
      <h3>{tr("DNS tunnel settings")}</h3>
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
      <p className="hint">
        {tr("MasterDNS and StormDNS include a SOCKS5 proxy. DNSTT and VayDNS need the server's upstream target to be a SOCKS5 proxy on the server side; Soar dials destinations through its own SOCKS5 listener.")}
      </p>
      <p className="hint">
        {tr("DNS tunnels are a last resort with low speed. On Linux use Local proxy mode.")}
      </p>
    </section>
  );
}
