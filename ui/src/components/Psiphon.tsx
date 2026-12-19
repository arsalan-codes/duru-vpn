import { country, regions } from "../countries";
import type { Settings } from "../types";
import { Switch } from "./ui";

export function Psiphon({
  settings: s,
  patch,
}: {
  settings: Settings;
  patch: (value: Partial<Settings>) => void;
}) {
  const protocol = s.psiphon_protocol;
  const cdn = protocol.startsWith("cdn");
  const codes =
    s.psiphon_region && !regions.includes(s.psiphon_region)
      ? [...regions, s.psiphon_region]
      : regions;
  return (
    <section className="psi" aria-label="Psiphon settings">
      <h3>Psiphon settings</h3>
      <label className="line">
        Country
        <select
          value={s.psiphon_region}
          onChange={(e) => patch({ psiphon_region: e.target.value })}
        >
          <option value="">🌐 Auto</option>
          {codes.map((code) => (
            <option key={code} value={code}>
              {country(code)}
            </option>
          ))}
        </select>
      </label>
      <label className="line">
        Protocol
        <select
          value={cdn ? "cdn" : protocol}
          onChange={(e) => patch({ psiphon_protocol: e.target.value })}
        >
          <option value="auto">Auto</option>
          <option value="normal">Normal</option>
          <option value="conduit">Conduit</option>
          <option value="cdn">CDN fronting</option>
        </select>
      </label>
      {cdn && (
        <label className="line">
          CDN transport
          <select
            value={protocol}
            onChange={(e) => patch({ psiphon_protocol: e.target.value })}
          >
            <option value="cdn">All available</option>
            <option value="cdn-https">HTTPS</option>
            <option value="cdn-http">HTTP</option>
            <option value="cdn-quic">QUIC</option>
          </select>
        </label>
      )}
      <div className="line">
        Aggressive mode
        <Switch
          checked={s.psiphon_aggressive}
          label="Aggressive mode"
          onChange={(psiphon_aggressive) => patch({ psiphon_aggressive })}
        />
      </div>
      <p className="hint">
        Auto uses provider defaults. Region availability varies. Aggressive mode
        starts more parallel attempts and may use more battery.
      </p>
      {protocol === "conduit" && (
        <p className="hint">
          Requires a provider with Conduit broker support. If unavailable,
          choose Auto or import a compatible profile.
        </p>
      )}
      {cdn && (
        <p className="hint">
          Requires compatible fronted servers. QUIC also requires UDP.
        </p>
      )}
    </section>
  );
}
