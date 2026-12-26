import { useEffect, useState } from "react";
import { backend } from "../bridge";
import { country } from "../countries";
import { tr } from "../i18n";
import { lanternChoiceUnavailable, lanternOptions } from "../lantern";
import type { LanternLocation, Settings } from "../types";

/**
 * Lantern location picker. The country list is whatever Lantern
 * offered this account on the last connection (cached by the
 * sidecar); it is not a fixed list and a free account may see fewer
 * countries. Smart Location stays the default, and an unavailable
 * saved choice falls back to it openly at connect time.
 */
export function Lantern({
  settings: s,
  patch,
  connected,
}: {
  settings: Settings;
  patch: (value: Partial<Settings>) => void;
  connected: boolean;
}) {
  const [locations, setLocations] = useState<LanternLocation[]>([]);
  useEffect(() => {
    let live = true;
    void backend
      .lanternLocations()
      .then((entries) => {
        if (live) setLocations(entries);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, []);
  const selected = s.lantern_country;
  const options = lanternOptions(locations, selected);
  const unavailable = lanternChoiceUnavailable(locations, selected);
  return (
    <section className="psi" aria-label={tr("Lantern settings")}>
      <h3>{tr("Lantern settings")}</h3>
      <label className="line">
        {tr("Location")}
        <select
          value={selected ?? ""}
          aria-label={tr("Lantern location")}
          onChange={(e) =>
            patch({ lantern_country: e.target.value || null })
          }
        >
          {options.map((option) =>
            option.value === "" ? (
              <option key="smart" value="">
                🌐 {tr("Smart Location (automatic)")}
              </option>
            ) : (
              <option key={option.value} value={option.value}>
                {country(option.value)}
                {option.cities.length > 0
                  ? ` · ${option.cities.join(", ")}`
                  : ""}
                {option.unavailable
                  ? ` — ${tr("not currently offered")}`
                  : ""}
              </option>
            ),
          )}
        </select>
      </label>
      {locations.length === 0 && (
        <p className="hint">
          {tr("Connect with Lantern once and the countries it offers this account will appear here.")}
        </p>
      )}
      {unavailable && (
        <p className="hint" role="alert">
          {tr("Lantern is not offering the selected country right now, so the connection uses Smart Location instead.")}
        </p>
      )}
      <p className="hint">
        {tr("Lantern decides which countries each account can use; on a free account the list is smaller and server selection is officially a Pro feature, so a chosen country is never guaranteed. If it is unavailable, Duru falls back to Smart Location and says so in the log.")}
      </p>
      {connected && (
        <p className="hint">
          {tr("Changing the location reconnects Lantern with the new choice.")}
        </p>
      )}
    </section>
  );
}
