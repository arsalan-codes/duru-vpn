import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { copyText } from "../format";
import { Icon } from "../icons";
import { tr } from "../i18n";

export function Spinner({ size = 16 }: { size?: number }) {
  return (
    <span
      className="spinner"
      style={{ width: size, height: size }}
      aria-hidden="true"
    />
  );
}

export function Badge({
  tone = "neutral",
  children,
}: {
  tone?: "neutral" | "good" | "warn" | "bad" | "accent";
  children: ReactNode;
}) {
  return (
    <span className="badge" data-tone={tone}>
      {children}
    </span>
  );
}

export function Notice({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="notice" role="alert">
      <span className="notice-icon">
        <Icon name="alert" size={16} />
      </span>
      <div className="notice-copy">
        <strong>{title}</strong>
        <p>{children}</p>
      </div>
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled = false,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className="switch"
      data-on={checked}
      disabled={disabled}
      onClick={() => onChange(!checked)}
    >
      <span className="switch-knob" />
    </button>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: Array<{ value: T; label: ReactNode }>;
  onChange: (value: T) => void;
}) {
  return (
    <div className="segmented" role="group">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={value === option.value}
          data-active={value === option.value}
          className="segmented-item"
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function Stepper({
  value,
  min,
  max,
  step = 1,
  onChange,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (value: number) => void;
}) {
  return (
    <div className="stepper">
      <button
        type="button"
        aria-label={tr("Decrease")}
        disabled={value <= min}
        onClick={() => onChange(Math.max(min, value - step))}
      >
        <Icon name="minus" size={14} />
      </button>
      <span className="stepper-value">{value}</span>
      <button
        type="button"
        aria-label={tr("Increase")}
        disabled={value >= max}
        onClick={() => onChange(Math.min(max, value + step))}
      >
        <Icon name="plus" size={14} />
      </button>
    </div>
  );
}

export function CopyButton({
  value,
  label,
  onResult,
  className = "",
}: {
  value: string;
  label: string;
  onResult?: (ok: boolean) => void;
  className?: string;
}) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  return (
    <button
      type="button"
      className={`icon-btn ${className}`.trim()}
      aria-label={label}
      title={label}
      onClick={async () => {
        const ok = await copyText(value);
        onResult?.(ok);
        if (ok) {
          setCopied(true);
          window.clearTimeout(timer.current);
          timer.current = window.setTimeout(() => setCopied(false), 1600);
        }
      }}
    >
      <Icon name={copied ? "check" : "copy"} size={14} />
    </button>
  );
}

export function Toast({
  kind,
  text,
}: {
  kind: "ok" | "error" | "info";
  text: string;
}) {
  return (
    <div className="toast" data-kind={kind} role="status">
      <Icon
        name={kind === "ok" ? "check" : kind === "error" ? "alert" : "info"}
        size={16}
      />
      <span>{text}</span>
    </div>
  );
}

export function PowerOrb({
  state,
  fraction,
  busy,
  onClick,
  disabled,
  title,
}: {
  state: string;
  fraction: number;
  busy: boolean;
  onClick: () => void;
  disabled: boolean;
  title: string;
}) {
  const radius = 52;
  const circumference = 2 * Math.PI * radius;
  const progress = Math.min(1, Math.max(0, fraction));
  const starting = state === "starting" || state === "blocked";

  return (
    <div className="orb-wrap">
      <button
        type="button"
        className="orb"
        data-state={state}
        onClick={onClick}
        disabled={disabled}
        aria-label={title}
        title={title}
      >
        <span className="orb-halo" aria-hidden="true" />
        <svg className="orb-ring" viewBox="0 0 120 120" aria-hidden="true">
          <defs>
            <linearGradient id="orb-grad" x1="18" y1="18" x2="102" y2="102" gradientUnits="userSpaceOnUse">
              <stop offset="0" stopColor="var(--ring-a)" />
              <stop offset="1" stopColor="var(--ring-b)" />
            </linearGradient>
          </defs>
          <circle className="orb-track" cx="60" cy="60" r={radius} />
          <circle
            className="orb-progress"
            cx="60"
            cy="60"
            r={radius}
            strokeDasharray={circumference}
            strokeDashoffset={circumference * (1 - progress)}
            transform="rotate(-90 60 60)"
          />
        </svg>
        <span className="orb-core">
          {busy ? <Spinner size={28} /> : <Icon name="power" size={30} />}
          {starting && <span className="orb-pct">{Math.round(progress * 100)}%</span>}
        </span>
      </button>
    </div>
  );
}

/** Confirmation stays in the app on WebViews that suppress window.confirm. */
export function ConfirmAction({
  label, message, onConfirm, disabled, className = "btn btn-quiet",
}: {
  label: string;
  message: string;
  onConfirm: () => void;
  disabled?: boolean;
  className?: string;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  return (
    <>
      <button type="button" className={className} disabled={disabled}
        aria-haspopup="dialog" onClick={() => dialog.current?.showModal()}>
        {label}
      </button>
      <dialog ref={dialog} className="connection-options confirm-action" aria-label={label}
        onClick={event => { if (event.target === event.currentTarget) dialog.current?.close(); }}>
        <div>
          <header><strong>{message}</strong></header>
          <button type="button" onClick={() => dialog.current?.close()}>{tr("Cancel")}</button>
          <button type="button" className="end-session" disabled={disabled}
            onClick={() => { dialog.current?.close(); onConfirm(); }}>
            {label}
          </button>
        </div>
      </dialog>
    </>
  );
}
