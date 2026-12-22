import { useState } from "react";
import { Switch } from "./ui";
import { native } from "../bridge";
import { saveSounds, soundsEnabled } from "../sounds";
import { Icon } from "../icons";
import {
  resolveTheme,
  themeLabel,
  type ThemeMode,
  type ResolvedTheme,
} from "../theme";

const OPTIONS: { mode: ThemeMode; label: string; description: string }[] = [
  {
    mode: "light",
    label: "Speedify Light",
    description: "Crisp white cards, soft ice-blue surfaces and azure accents.",
  },
  {
    mode: "dark",
    label: "Speedify Dark",
    description: "Deep navy panels with glowing blue-to-cyan highlights.",
  },
  {
    mode: "system",
    label: "Follow system",
    description: "Switch automatically with your device appearance.",
  },
];

function Preview({ mode }: { mode: ThemeMode }) {
  if (mode === "system") {
    return (
      <span className="theme-preview" data-preview="system" aria-hidden="true">
        <span className="tp-half" data-half="light" />
        <span className="tp-half" data-half="dark" />
        <span className="tp-preview-ui">
          <span className="tp-bar">
            <i className="tp-logo" />
            <i className="tp-pill" />
          </span>
          <span className="tp-orb" />
          <span className="tp-lines">
            <i />
            <i />
            <i />
          </span>
        </span>
      </span>
    );
  }
  return (
    <span className="theme-preview" data-preview={mode} aria-hidden="true">
      <span className="tp-bar">
        <i className="tp-logo" />
        <i className="tp-pill" />
        <i className="tp-dot" />
      </span>
      <span className="tp-orb" />
      <span className="tp-lines">
        <i />
        <i />
        <i />
      </span>
      <span className="tp-cards">
        <i />
        <i />
      </span>
    </span>
  );
}

export function AppearancePanel({
  theme,
  mobile,
  sounds,
  onChange,
}: {
  theme: ThemeMode;
  mobile: boolean;
  sounds?: boolean;
  onChange: (mode: ThemeMode) => void;
}) {
  const [enabled, setEnabled] = useState(() => mobile ? sounds ?? true : soundsEnabled());
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  async function toggleSound(value: boolean) {
    setSaving(true);
    setError("");
    try {
      if (mobile) await native("vpn_control", { action: value ? "unmute" : "mute" });
      else saveSounds(value);
      setEnabled(value);
    } catch {
      setError("Could not save your sound preference.");
    } finally { setSaving(false); }
  }
  const resolved: ResolvedTheme = resolveTheme(theme);
  return (
    <section className="card form-card services appearance-panel">
      <div className="appearance-head">
        <h2>Theme &amp; appearance</h2>
        <p className="hint">
          Changes apply immediately on this device.
        </p>
      </div>
      <div className="preference-row">
        <div><strong>Connection sounds</strong><small>Play a short chime on connect and disconnect.</small></div>
        <Switch label="Connection sounds" checked={enabled} disabled={saving} onChange={toggleSound}/>
      </div>
      {error && <p className="field-error" role="alert">{error}</p>}
      <div className="theme-options" role="radiogroup" aria-label="Application theme">
        {OPTIONS.map((option) => {
          const active = theme === option.mode;
          return (
            <button
              key={option.mode}
              type="button"
              role="radio"
              aria-checked={active}
              aria-pressed={active}
              className="theme-option"
              data-active={active || undefined}
              onClick={() => onChange(option.mode)}
            >
              <Preview mode={option.mode} />
              <span className="theme-option-copy">
                <strong>
                  {option.label}
                  {active && (
                    <span className="theme-active">
                      <Icon name="check" size={12} />
                      Active
                    </span>
                  )}
                </strong>
                <small>{option.description}</small>
              </span>
            </button>
          );
        })}
      </div>
      <div className="theme-palette-card">
        <div>
          <strong>Speedify palette</strong>
          <small>
            {theme === "system"
              ? `Following system · currently ${themeLabel(resolved)}`
              : `${themeLabel(theme)} theme active`}
            {" · "}dashboard, settings, logs, updater and notifications follow
            the selected theme.
          </small>
        </div>
        <div className="theme-swatches" aria-hidden="true">
          <span style={{ background: "#0a8cff" }} title="Azure" />
          <span style={{ background: "#00c2ff" }} title="Cyan" />
          <span style={{ background: "#10c9a6" }} title="Teal" />
          <span style={{ background: "#06162a" }} title="Navy" />
        </div>
      </div>
    </section>
  );
}
