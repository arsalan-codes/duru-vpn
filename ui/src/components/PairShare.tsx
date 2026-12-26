import { useEffect, useMemo, useState } from "react";
import QRCode from "qrcode";
import { backend } from "../bridge";
import { errorText } from "../format";
import { Icon } from "../icons";
import {
  createPairCode,
  proxyLink,
  validPairCode,
  validSharePort,
} from "../pairshare";
import type { Platform, Settings, ShareAddress, ShareStatus } from "../types";
import { tr } from "../i18n";
import { CopyButton, Switch } from "./ui";
import "./pairshare.css";

export function PairSharePanel({
  settings,
  patch,
  platform,
  connected,
  onCopied,
}: {
  settings: Settings;
  patch: (patch: Partial<Settings>) => void;
  platform: Platform;
  connected: boolean;
  onCopied: (ok: boolean) => void;
}) {
  const [status, setStatus] = useState<ShareStatus | null>(null);
  const [statusError, setStatusError] = useState("");
  const [selected, setSelected] = useState("");
  const [qr, setQr] = useState("");
  const [portText, setPortText] = useState(String(settings.share_port));
  const [portTouched, setPortTouched] = useState(false);
  const enabled = settings.share_enabled;

  useEffect(() => {
    setPortText(String(settings.share_port));
    setPortTouched(false);
  }, [settings.share_port]);

  useEffect(() => {
    if (!enabled) {
      setStatus(null);
      setStatusError("");
      return;
    }
    let alive = true;
    let timer = 0;
    async function read() {
      try {
        const next = await backend.shareStatus();
        if (alive) {
          setStatus(next);
          setStatusError("");
        }
      } catch (error) {
        if (alive) setStatusError(errorText(error));
      } finally {
        if (alive) timer = window.setTimeout(read, 1800);
      }
    }
    void read();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [enabled, settings.share_port]);

  const ordered = useMemo(
    () =>
      [...(status?.addresses ?? [])].sort(
        (a, b) =>
          Number(b.primary) - Number(a.primary) ||
          a.label.localeCompare(b.label) ||
          a.address.localeCompare(b.address),
      ),
    [status?.addresses],
  );
  const chosen: ShareAddress | undefined =
    ordered.find((item) => item.address === selected) ??
    ordered.find((item) => item.primary) ??
    ordered[0];

  const active = Boolean(status?.active);
  const serverError = status?.error || statusError;
  const host = chosen?.address ?? "";
  const port = settings.share_port;
  const password = settings.share_password;
  const httpLink =
    host && password && validPairCode(password)
      ? proxyLink("http", host, port, settings.share_username, password)
      : "";
  const socksLink =
    host && password && validPairCode(password)
      ? proxyLink("socks5", host, port, settings.share_username, password)
      : "";
  const address = host ? `${host}:${port}` : "";

  useEffect(() => {
    let alive = true;
    if (!enabled || !httpLink) {
      setQr("");
      return;
    }
    QRCode.toDataURL(httpLink, {
      errorCorrectionLevel: "M",
      margin: 1,
      width: 240,
      color: { dark: "#0f172a", light: "#ffffff" },
    })
      .then((url) => {
        if (alive) setQr(url);
      })
      .catch(() => {
        if (alive) setQr("");
      });
    return () => {
      alive = false;
    };
  }, [enabled, httpLink]);

  const portValue = Number(portText.trim());
  const portInvalid = !validSharePort(portValue);
  const portError = portTouched && portInvalid;

  function applyPort() {
    setPortTouched(true);
    const value = Number(portText.trim());
    if (!validSharePort(value)) return;
    if (value !== settings.share_port) patch({ share_port: value });
  }

  function toggle(on: boolean) {
    if (on && !validPairCode(password)) {
      patch({ share_enabled: true, share_password: createPairCode() });
    } else {
      patch({ share_enabled: on });
    }
  }

  const state = !enabled ? "off" : serverError ? "error" : active ? "active" : "waiting";
  const title = !enabled
    ? tr("Pair & Share is off")
    : serverError
      ? tr("Pair & Share needs attention")
      : active
        ? tr("Sharing is active")
        : connected
          ? tr("Starting Pair & Share…")
          : tr("Waiting for a VPN connection");
  const activePort = status?.port ?? port;
  const detail = !enabled
    ? tr("Turn it on to share this device's VPN connection with nearby devices.")
    : serverError
      ? serverError
      : active
        ? status?.clients === 1
          ? tr("{n} active connection · HTTP & SOCKS5 on port {port}", { n: status.clients, port: activePort })
          : tr("{n} active connections · HTTP & SOCKS5 on port {port}", { n: status?.clients ?? 0, port: activePort })
        : connected
          ? tr("The local proxy opens as soon as the tunnel is ready.")
          : tr("Pairing values are ready. Sharing starts when you connect.");

  return (
    <section className="card form-card pair-share" aria-label={tr("Pair & Share")}>
      <div className="card-head">
        <div>
          <h2>{tr("Pair & Share")}</h2>
          <p>{tr("Share this device's VPN connection as a local proxy on the same Wi-Fi or hotspot.")}</p>
        </div>
        <span className="card-icon">
          <Icon name="share" size={17} />
        </span>
      </div>

      <div className="line pair-toggle">
        <div>
          <div>{tr("Share local proxy")}</div>
          <p className="hint">{tr("Nearby devices use one address, port and pairing code. No extra app is needed.")}</p>
        </div>
        <Switch label={tr("Pair & Share")} checked={enabled} onChange={toggle} />
      </div>

      <div className="pair-status" data-state={state} role="status">
        <span className="pair-status-dot" aria-hidden="true" />
        <div>
          <strong>{title}</strong>
          <span>{detail}</span>
        </div>
      </div>

      {!enabled && (
        <div className="pair-intro">
          <div className="pair-feature">
            <Icon name="wifi" size={16} />
            <span>{tr("Works over Wi-Fi, a hotspot or USB tethering.")}</span>
          </div>
          <div className="pair-feature">
            <Icon name="globe" size={16} />
            <span>{tr("One port speaks both HTTP and SOCKS5.")}</span>
          </div>
          <div className="pair-feature">
            <Icon name="shield" size={16} />
            <span>{tr("Pairing code required. Local destinations are blocked.")}</span>
          </div>
        </div>
      )}

      {enabled && (
        <>
          {serverError && (
            <p className="field-error pair-error" role="alert">
              {serverError}
            </p>
          )}

          <div className="pair-grid">
            <div className="pair-qr-card">
              {qr ? (
                <img className="pair-qr" src={qr} alt={tr("Pair & Share QR code")} />
              ) : (
                <div className="pair-qr-placeholder" aria-hidden="true">
                  <Icon name="share" size={24} />
                </div>
              )}
              <span>{host ? tr("QR proxy link") : tr("No network address")}</span>
            </div>

            <div className="pair-pairing">
              <div className="pair-field">
                <span className="field-label">{tr("Proxy address")}</span>
                <div className="pair-value-row">
                  <code>{address || "—"}</code>
                  {address && (
                    <CopyButton
                      value={address}
                      label={tr("Copy proxy address")}
                      onResult={onCopied}
                    />
                  )}
                </div>
              </div>
              <div className="pair-field">
                <span className="field-label">{tr("Protocol")}</span>
                <div className="pair-value-row">
                  <code>HTTP &amp; SOCKS5</code>
                </div>
              </div>
              <div className="pair-field">
                <span className="field-label">{tr("Username")}</span>
                <div className="pair-value-row">
                  <code>{settings.share_username}</code>
                  <CopyButton
                    value={settings.share_username}
                    label={tr("Copy username")}
                    onResult={onCopied}
                  />
                </div>
              </div>
              <div className="pair-field">
                <span className="field-label">{tr("Pairing code")}</span>
                <div className="pair-value-row">
                  <code className="pair-code">{password || "—"}</code>
                  {password && (
                    <CopyButton
                      value={password}
                      label={tr("Copy pairing code")}
                      onResult={onCopied}
                    />
                  )}
                </div>
              </div>
            </div>
          </div>

          {ordered.length > 1 && (
            <div className="pair-addresses">
              <span className="field-label">{tr("Share on")}</span>
              <div
                className="pair-address-list"
                role="group"
                aria-label={tr("Share network address")}
              >
                {ordered.map((item) => (
                  <button
                    key={`${item.interface}-${item.address}`}
                    type="button"
                    className="pair-address"
                    data-active={item.address === host || undefined}
                    aria-pressed={item.address === host}
                    onClick={() => setSelected(item.address)}
                  >
                    <span>{item.label}</span>
                    <small>
                      {item.address} · {item.interface}
                    </small>
                  </button>
                ))}
              </div>
            </div>
          )}

          {!host && (
            <p className="pair-warning">
              {tr("No Wi-Fi, Ethernet or hotspot address is available. Connect this device to a local network first.")}
            </p>
          )}

          {httpLink && socksLink && (
            <div className="pair-links">
              <div className="pair-link-row">
                <span className="field-label">{tr("HTTP link")}</span>
                <code>{httpLink}</code>
                <CopyButton
                  value={httpLink}
                  label={tr("Copy HTTP proxy link")}
                  onResult={onCopied}
                />
              </div>
              <div className="pair-link-row">
                <span className="field-label">{tr("SOCKS5 link")}</span>
                <code>{socksLink}</code>
                <CopyButton
                  value={socksLink}
                  label={tr("Copy SOCKS5 proxy link")}
                  onResult={onCopied}
                />
              </div>
            </div>
          )}

          <div className="pair-settings">
            <div className="form-field pair-port-field">
              <label className="field-label" htmlFor="pair-share-port">
                {tr("Proxy port")}
              </label>
              <input
                id="pair-share-port"
                className="input mono"
                dir="ltr"
                inputMode="numeric"
                autoComplete="off"
                spellCheck={false}
                value={portText}
                aria-invalid={portError}
                onChange={(event) => {
                  setPortText(event.target.value);
                  if (portTouched) setPortTouched(false);
                }}
                onBlur={applyPort}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    event.currentTarget.blur();
                  }
                }}
              />
              {portError && (
                <p className="field-error" role="alert">
                  {tr("Enter a port between 1024 and 65535.")}
                </p>
              )}
              <p className="hint">
                {tr("One port serves both HTTP and SOCKS5. Changing it does not restart the VPN.")}
              </p>
            </div>

            <div className="pair-actions">
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => patch({ share_password: createPairCode() })}
              >
                <Icon name="refresh" size={14} />
                {tr("New pairing code")}
              </button>
              <span className="hint">
                {tr("Rotating revokes access for devices using the old code.")}
              </span>
            </div>
          </div>

          <ul className="pair-notes">
            <li>
              {tr("On the other device, open the Wi-Fi or app proxy settings, choose HTTP or SOCKS5 and enter the values above.")}
            </li>
            <li>
              {tr("The proxy protocol is not encrypted between devices. Use Pair & Share only on a Wi-Fi or hotspot you trust.")}
            </li>
            <li>
              {tr("Shared traffic uses the active VPN route and stops when the VPN disconnects. Local and private destinations are blocked.")}
            </li>
            <li>
              {tr("Anyone with the QR code or pairing code can use your VPN while sharing is on.")}
            </li>
            {platform === "windows" && (
              <li>
                {tr("If Windows Firewall asks, allow Duru VPN on private networks so nearby devices can reach the proxy. If they still cannot connect, check that the network is set to Private, not Public.")}
              </li>
            )}
          </ul>
        </>
      )}
    </section>
  );
}
