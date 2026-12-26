import { useEffect, useState } from "react";
import QRCode from "qrcode";
import { copyText } from "../format";
import { Icon } from "../icons";
import { LATEST_RELEASE_URL, SHARE_APP_URL } from "../shareapp";
import { tr } from "../i18n";
import { CopyButton } from "./ui";
import "./shareapp.css";

/**
 * "Share Duru VPN" panel: a big offline-generated QR code that points at the
 * public download page. The page resolves the latest GitHub release at scan
 * time and recommends the APK for the scanning phone's architecture, so this
 * QR stays correct for every future version. It encodes only the fixed
 * public URL — never any user data.
 */
export function ShareAppPanel({
  version,
  onCopied,
}: {
  version: string;
  onCopied: (ok: boolean) => void;
}) {
  const [qr, setQr] = useState("");
  const [qrError, setQrError] = useState(false);
  const [shareNote, setShareNote] = useState("");

  useEffect(() => {
    let alive = true;
    // Generated locally by the bundled qrcode library; no network, no
    // external QR service ever sees the link.
    QRCode.toDataURL(SHARE_APP_URL, {
      errorCorrectionLevel: "M",
      margin: 2,
      width: 512,
      color: { dark: "#0f172a", light: "#ffffff" },
    })
      .then((url) => {
        if (alive) setQr(url);
      })
      .catch(() => {
        if (alive) setQrError(true);
      });
    return () => {
      alive = false;
    };
  }, []);

  async function share() {
    const payload = {
      title: "Duru VPN",
      text: tr("Download the latest Duru VPN for your phone:"),
      url: SHARE_APP_URL,
    };
    try {
      if (typeof navigator.share === "function") {
        await navigator.share(payload);
        setShareNote("");
        return;
      }
      throw new Error("Web Share unavailable");
    } catch (error) {
      // User dismissed the share sheet: not an error worth reporting.
      if (error instanceof DOMException && error.name === "AbortError") return;
      const ok = await copyText(SHARE_APP_URL);
      onCopied(ok);
      setShareNote(
        ok
          ? tr("Share sheet unavailable here, so the link was copied instead.")
          : tr("Could not share or copy here; use the copy button next to the link."),
      );
    }
  }

  return (
    <section className="card form-card share-app" aria-label={tr("Share Duru VPN")}>
      <div className="card-head">
        <div>
          <h2>{tr("Share Duru VPN")}</h2>
          <p>
            {tr("Let a friend scan this code to download the latest version for their own phone. The page picks the right APK for their device architecture, so the code stays correct for every future release.")}
          </p>
        </div>
        <span className="card-icon">
          <Icon name="share" size={17} />
        </span>
      </div>

      <div className="share-app-qr-card">
        {qr ? (
          <img
            className="share-app-qr"
            src={qr}
            alt={tr("QR code linking to {url}", { url: SHARE_APP_URL })}
          />
        ) : (
          <div className="share-app-qr-placeholder" aria-hidden="true">
            <Icon name="share" size={28} />
          </div>
        )}
        <strong>{tr("Scan to download Duru VPN")}</strong>
        <span>
          {version
            ? tr("Latest release, matched to the scanning phone · you run {version}", { version })
            : tr("Latest release, matched to the scanning phone")}
        </span>
      </div>
      {qrError && (
        <p className="field-error" role="alert">
          {tr("The QR code could not be generated here; share the link below instead.")}
        </p>
      )}

      <div className="share-app-link-row">
        <code dir="ltr">{SHARE_APP_URL}</code>
        <CopyButton
          value={SHARE_APP_URL}
          label={tr("Copy download link")}
          onResult={onCopied}
        />
      </div>

      <div className="share-app-actions">
        <button type="button" className="btn btn-primary" onClick={() => void share()}>
          <Icon name="share" size={15} />
          {tr("Share link")}
        </button>
        <a
          className="btn btn-ghost"
          href={LATEST_RELEASE_URL}
          target="_blank"
          rel="noreferrer"
        >
          <Icon name="external" size={15} />
          {tr("Latest release on GitHub")}
        </a>
      </div>
      {shareNote && <p className="hint">{shareNote}</p>}

      <ul className="share-app-notes">
        <li>
          {tr("The code contains only the public download link — no account, no settings, nothing about you.")}
        </li>
        <li>
          {tr("Downloads come straight from the official GitHub release, with sizes and SHA256 checksums shown on the page.")}
        </li>
        <li>
          {tr("Android will warn about installing an app from outside the Play Store and ask your friend to allow installs from their browser. That is expected for a direct APK; they can turn the permission back off afterwards.")}
        </li>
      </ul>
    </section>
  );
}
