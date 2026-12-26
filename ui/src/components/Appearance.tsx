import { useState } from "react";
import { Switch } from "./ui";
import { native } from "../bridge";
import { saveSounds, soundsEnabled } from "../sounds";
import { Icon } from "../icons";
import { translate as t, tr, type Language } from "../i18n";
import {
  resolveTheme,
  themeLabel,
  type ThemeMode,
  type ResolvedTheme,
} from "../theme";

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
  language,
  onLanguage,
}: {
  theme: ThemeMode;
  mobile: boolean;
  sounds?: boolean;
  onChange: (mode: ThemeMode) => void;
  language: Language;
  onLanguage: (language: Language) => void;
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
      setError(tr("Could not save your sound preference."));
    } finally { setSaving(false); }
  }
  const resolved: ResolvedTheme = resolveTheme(theme);
  const OPTIONS: { mode: ThemeMode; label: string; description: string }[] = [
    {
      mode: "light",
      label: tr("Speedify Light"),
      description: tr("Crisp white cards, soft ice-blue surfaces and azure accents."),
    },
    {
      mode: "dark",
      label: tr("Speedify Dark"),
      description: tr("Deep navy panels with glowing blue-to-cyan highlights."),
    },
    {
      mode: "system",
      label: tr("Follow system"),
      description: tr("Switch automatically with your device appearance."),
    },
  ];
  return (
    <section className="card form-card services appearance-panel">
      <div className="appearance-head">
        <h2>{tr("Theme & appearance")}</h2>
        <p className="hint">
          {tr("Changes apply immediately on this device.")}
        </p>
      </div>
      <div className="preference-row">
        <div><strong>{tr("Connection sounds")}</strong><small>{tr("Play a short chime on connect and disconnect.")}</small></div>
        <Switch label={tr("Connection sounds")} checked={enabled} disabled={saving} onChange={toggleSound}/>
      </div>
      {error && <p className="field-error" role="alert">{error}</p>}
      <div className="preference-row">
        <div><strong>{t("language.title")}</strong><small>{t("language.note")}</small></div>
        <div className="language-options" role="radiogroup" aria-label={t("language.title")}>
          {(["en", "fa"] as const).map((option) => (
            <button
              key={option}
              type="button"
              role="radio"
              aria-checked={language === option}
              aria-pressed={language === option}
              data-active={language === option || undefined}
              onClick={() => onLanguage(option)}
            >
              {t(option === "fa" ? "language.fa" : "language.en")}
            </button>
          ))}
        </div>
      </div>
      <div className="theme-options" role="radiogroup" aria-label={tr("Application theme")}>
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
                      {tr("Active")}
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
          <strong>{tr("Speedify palette")}</strong>
          <small>
            {theme === "system"
              ? tr("Following system · currently {theme}", { theme: tr(themeLabel(resolved)) })
              : tr("{theme} theme active", { theme: tr(themeLabel(theme)) })}
            {" · "}
            {tr("dashboard, settings, logs, updater and notifications follow the selected theme.")}
          </small>
        </div>
        <div className="theme-swatches" aria-hidden="true">
          <span style={{ background: "#0a8cff" }} title={tr("Azure")} />
          <span style={{ background: "#00c2ff" }} title={tr("Cyan")} />
          <span style={{ background: "#10c9a6" }} title={tr("Teal")} />
          <span style={{ background: "#06162a" }} title={tr("Navy")} />
        </div>
      </div>
    </section>
  );
}
