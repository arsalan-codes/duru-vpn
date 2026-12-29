import { readPreference, savePreference } from "./privacy";
import { useCallback, useEffect, useRef, useState } from "react";
import { useConnectionSounds } from "./sounds";
import { backend, closeWindow, deferWindowClose, isTauri } from "./bridge";

import { useAutomaticFeedback } from "./components/Services";
import { Titlebar } from "./components/Titlebar";
import { UpdateNotice } from "./components/UpdateNotice";
import { Spinner, Toast } from "./components/ui";
import { engineInfo, errorText, parseListen } from "./format";
import { sameSettingsExceptShare } from "./pairshare";
import { Icon } from "./icons";
import {
  applyLanguage,
  storedLanguage,
  translate as t,
  tr,
  type Language,
} from "./i18n";
import {
  applyTheme,
  saveTheme,
  storedTheme,
  watchSystemTheme,
  type ThemeMode,
} from "./theme";

import { Dashboard } from "./pages/Dashboard";
import { LogsPage } from "./pages/Logs";
import { SettingsPage } from "./pages/Settings";
import type { Busy, ExitCheck, Page, Settings, UiState } from "./types";

type ToastKind = "ok" | "error" | "info";

export default function App() {
  const [data, setData] = useState<UiState | null>(null);
  useAutomaticFeedback(data);
  useConnectionSounds(data);
  const [fatal, setFatal] = useState<string | null>(null);
  const [page, setPage] = useState<Page>(() => {
    const hash = window.location.hash.replace("#", "");
    return hash === "settings" || hash === "logs" ? hash : "dashboard";
  });
  const [settingsPanel, setSettingsPanel] = useState(-1);
  const pageRef = useRef(page);
  pageRef.current = page;
  const [busy, setBusy] = useState<Busy>(null);
  const [toast, setToast] = useState<{
    kind: ToastKind;
    text: string;
    id: number;
  } | null>(null);
  const [exit, setExit] = useState<ExitCheck | null>(null);
  const [exitError, setExitError] = useState<string | null>(null);
  const [draft, setDraft] = useState<Settings | null>(null);
  const [dirty, setDirty] = useState(false);
  const [rotate, setRotate] = useState(() => readPreference("rotation"));
  const [theme, setTheme] = useState<ThemeMode>(() => storedTheme());
  const [language, setLanguage] = useState<Language>(() => storedLanguage());

  useEffect(() => {
    applyLanguage(language);
  }, [language]);

  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return;
    return watchSystemTheme(() => applyTheme("system"));
  }, [theme]);

  const changeTheme = useCallback((mode: ThemeMode) => {
    saveTheme(mode);
    setTheme(mode);
  }, []);

  const [closePending, setClosePending] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [adminDeclined, setAdminDeclined] = useState(false);
  const autoConnectDone = useRef(false);
  const connectRevision = useRef(-1);
  const draftRevision = useRef(0);
  const dirtyRef = useRef(false);
  const busyRef = useRef<Busy>(null);
  const stateEpoch = useRef(0);
  const dataRef = useRef<UiState | null>(null);
  const draftRef = useRef<Settings | null>(null);
  const saveRef = useRef(false);

  const updateBusy = useCallback((value: Busy) => {
    busyRef.current = value;
    setBusy(value);
  }, []);
  const toastTimer = useRef<number | undefined>(undefined);
  const actionSeq = useRef(0);

  useEffect(() => {
    const suffix = `${window.location.search}#${page}`;
    try {
      window.history.replaceState(
        null,
        "",
        `${window.location.pathname}${suffix}`,
      );
    } catch {
      // Custom protocols may disallow history updates; navigation still works.
    }
    const body = document.querySelector<HTMLElement>(".page-body");
    body?.scrollTo({ top: 0, behavior: "auto" });
  }, [page]);

  useEffect(() => () => window.clearTimeout(toastTimer.current), []);

  const showToast = useCallback((kind: ToastKind, text: string) => {
    setToast({ kind, text, id: Date.now() });
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), 3600);
  }, []);

  const applyState = useCallback((next: UiState) => {
    dataRef.current = next;
    setData(next);
    setFatal(null);
    setDraft((current) =>
      dirtyRef.current && current ? current : next.settings,
    );
  }, []);

  const refresh = useCallback(async () => {
    try {
      const epoch = stateEpoch.current;
      const next = await backend.getState(pageRef.current !== "dashboard");
      if (epoch === stateEpoch.current) applyState(next);
    } catch (error) {
      setFatal(errorText(error));
    }
  }, [applyState]);

  useEffect(() => {
    let alive = true;
    let timer = 0;
    let reading = false;
    const tick = async () => {
      if (reading || !alive) return;
      window.clearTimeout(timer);
      reading = true;
      try {
        const epoch = stateEpoch.current;
        const next = await backend.getState(pageRef.current !== "dashboard");
        if (alive && epoch === stateEpoch.current) applyState(next);
      } catch (error) {
        if (alive) setFatal(errorText(error));
      } finally {
        reading = false;
        const idle = dataRef.current?.engine === "stopped" && !busyRef.current;
        const delay = document.hidden ? 8000 : idle ? 3500 : 1200;
        if (alive) timer = window.setTimeout(tick, delay);
      }
    };

    const wake = () => { if (!document.hidden) void tick(); };
    document.addEventListener("visibilitychange", wake);
    void tick();
    return () => {
      document.removeEventListener("visibilitychange", wake);
      alive = false;
      window.clearTimeout(timer);
    };
  }, [applyState]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }
      if (event.key === "1") setPage("dashboard");
      else if (event.key === "2") setPage("settings");
      else if (event.key === "3") setPage("logs");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  async function controlVpn(
    action: "pause" | "pause5" | "resume",
  ): Promise<boolean> {
    stateEpoch.current++;
    try {
      if (action === "pause") await backend.pauseVpn();
      else if (action === "pause5") await backend.pauseVpn5Min();
      else await backend.resumeVpn();
      return true;
    } catch (error) {
      showToast("error", errorText(error));
      return false;
    } finally {
      stateEpoch.current++;
      // Refresh immediately: after Pause 5 min the UI must not keep
      // saying "Connected" until the next poll.
      await refresh();
    }
  }

  const handleCopied = useCallback(
    (ok: boolean) => {
      showToast(
        ok ? "ok" : "error",
        ok ? t("action.copied") : t("toast.copyFailed"),
      );
    },
    [showToast, t],
  );

  const start = useCallback(async () => {
    if (busyRef.current || dirtyRef.current) return;
    const seq = ++actionSeq.current;
    stateEpoch.current++;
    updateBusy("start");
    setExit(null);
    setExitError(null);
    try {
      await backend.startEngine();
      setAdminDeclined(false);
      if (actionSeq.current === seq) await refresh();
    } catch (error) {
      if (errorText(error) === "admin_declined") {
        // UAC declined: nothing connected, nothing changed. Offer an
        // explicit choice instead of silently falling back.
        setAdminDeclined(true);
      } else if (actionSeq.current === seq) showToast("error", errorText(error));
    } finally {
      if (actionSeq.current === seq) updateBusy(null);
    }
  }, [refresh, showToast, updateBusy]);

  // Elevated relaunch for System Tunnel: connect once automatically.
  useEffect(() => {
    if (!data?.autoConnect || autoConnectDone.current) return;
    if (data.engine !== "stopped" && data.engine !== "error") return;
    autoConnectDone.current = true;
    void start();
  }, [data, start]);

  const stop = useCallback(async () => {
    if (busyRef.current === "stop" || busyRef.current === "save") return;
    const seq = ++actionSeq.current;
    stateEpoch.current++;
    updateBusy("stop");
    try {
      await backend.stopEngine();
      if (actionSeq.current !== seq) return;
      setExit(null);
      setExitError(null);
      await refresh();
    } catch (error) {
      if (actionSeq.current === seq) showToast("error", errorText(error));
    } finally {
      if (actionSeq.current === seq) updateBusy(null);
    }
  }, [refresh, showToast, updateBusy]);

  const reconnect = useCallback(async () => {
    if (busyRef.current || dirtyRef.current) return;
    const seq = ++actionSeq.current;
    stateEpoch.current++;
    updateBusy("stop");
    setExit(null);
    setExitError(null);
    try {
      const needsAdmin =
        dataRef.current?.platform === "windows" &&
        dataRef.current?.settings.tun_enabled &&
        !dataRef.current?.elevated;
      if (!needsAdmin) {
        await backend.stopEngine();
        if (seq !== actionSeq.current) return;
      }
      updateBusy("start");
      await backend.startEngine();
      setAdminDeclined(false);
    } catch (error) {
      if (errorText(error) === "admin_declined") setAdminDeclined(true);
      else if (seq === actionSeq.current) showToast("error", errorText(error));
    } finally {
      if (seq === actionSeq.current) {
        stateEpoch.current++;
        updateBusy(null);
        await refresh();
      }
    }
  }, [refresh, showToast, updateBusy]);

  const test = useCallback(async () => {
    if (busyRef.current) return;
    const seq = ++actionSeq.current;
    updateBusy("test");
    setExitError(null);
    try {
      const result = await backend.exitCheck();
      if (actionSeq.current !== seq) return;
      setExit(result);
      const backendKind = data?.snapshot?.backend || data?.settings.backend;
      const aetherMode =
        data?.snapshot?.aether_mode || data?.settings.aether_mode;
      const endsInTor = backendKind === "chain" ? aetherMode?.endsWith("tor") : backendKind !== "lantern" && backendKind !== "subscription" && backendKind !== "xray" && backendKind !== "sing-box" && backendKind !== "psiphon" && backendKind !== "proton" &&
        (backendKind !== "aether" || aetherMode === "aether-tor");
      if (endsInTor) {
        showToast(
          result.is_tor ? "ok" : "error",
          result.is_tor ? t("toast.exitOk") : t("toast.exitBad"),
        );
      } else {
        showToast("ok", backendKind === "aether" ? t("toast.exitWarpOk") : tr("Exit check passed."));
      }
    } catch (error) {
      if (actionSeq.current !== seq) return;
      setExitError(errorText(error));
      showToast("error", t("exit.failed"));
    } finally {
      if (actionSeq.current === seq) updateBusy(null);
    }
  }, [data, showToast, updateBusy]);

  const patch = useCallback((value: Partial<Settings>) => {
    if (busyRef.current === "test") {
      actionSeq.current++;
      updateBusy(null);
    }
    draftRevision.current++;
    if (connectRevision.current >= 0) connectRevision.current = draftRevision.current;
    dirtyRef.current = true;
    setDraft((current) => (current ? { ...current, ...value } : current));
    setDirty(true);
    setSaveError(null);
  }, [updateBusy]);

  const discard = useCallback(() => {
    if (saveRef.current || !dataRef.current) return;
    draftRevision.current++;
    connectRevision.current = -1;
    dirtyRef.current = false;
    setDraft(dataRef.current.settings);
    setDirty(false);
    setSaveError(null);
  }, []);

  const listen = draft && parseListen(draft.socks_listen);
  const validation = listen && (
    data?.mobile && draft?.bypass_enabled && draft.bypass_mode === "only" && !draft.bypass_apps.length
      ? tr("Select at least one app in Only selected mode.")
      : !listen.ok
      ? tr("Enter a valid listening address and port.")
      : (draft?.backend === "aether" && !listen.loopback)
        ? tr("Aether requires a loopback listening address.")
        : (draft && ["proton","chain","psiphon","subscription","lantern","xray","sing-box"].includes(draft.backend) && !["127.0.0.1", "localhost"].includes(listen.host))
          ? tr("This mode requires the SOCKS listener on 127.0.0.1.")
          : null
  );
  draftRef.current = draft;

  // Save a concrete settings snapshot and restart/start an active managed
  // engine when needed. Settings drafts are only persisted from an explicit
  // action (Done, Dashboard quick mode, or window-close save), never while
  // browsing options connected.
  const persistDraft = useCallback(async (next: Settings, revision: number): Promise<boolean> => {
    if (saveRef.current) return false;
    const current = dataRef.current;
    if (!current) return false;
    saveRef.current = true;
    stateEpoch.current++;
    const manager = current.settings;
    const shareOnly =
      Boolean(manager) &&
      sameSettingsExceptShare(
        manager as unknown as Record<string, unknown>,
        next as unknown as Record<string, unknown>,
      );
    const restart =
      current.managed && engineInfo(current).active && !current.trafficPaused && !shareOnly;
    updateBusy("save");
    try {
      await backend.saveSettings(next);
      stateEpoch.current++;
      if (dataRef.current) {
        dataRef.current = { ...dataRef.current, settings: next };
      }
      if (draftRevision.current === revision) {
        dirtyRef.current = false;
        setDirty(false);
      }
      setSaveError(null);
      if (current.trafficPaused) {
        showToast("info", tr("Settings saved for the next connection. The paused tunnel is unchanged."));
      } else if (restart || (connectRevision.current === revision && draftRevision.current === revision && current.engine !== "external")) {
        setExit(null);
        setExitError(null);
        try {
          const needsAdmin =
            current.platform === "windows" && next.tun_enabled && !current.elevated;
          if (restart && !needsAdmin) await backend.stopEngine();
          await backend.startEngine();
          setAdminDeclined(false);
          if (connectRevision.current === revision) {
            connectRevision.current = -1;
            setPage("dashboard");
          }
        } catch (error) {
          if (errorText(error) === "admin_declined") setAdminDeclined(true);
          else showToast("error", tr("Settings saved. Reconnect failed. {error}", { error: errorText(error) }));
        }
      } else if (current.engine === "external") {
        showToast("info", tr("Settings saved. Restart the external engine to apply them."));
      }
      stateEpoch.current++;
      await refresh();
      return true;
    } catch (error) {
      if (draftRevision.current === revision) setSaveError(errorText(error));
      return false;
    } finally {
      saveRef.current = false;
      updateBusy(null);
    }
  }, [refresh, showToast, updateBusy]);

  const connectWithoutTun = useCallback(() => {
    setAdminDeclined(false);
    const current = dataRef.current;
    if (!current) return;
    const next = { ...current.settings, tun_enabled: false };
    draftRevision.current++;
    dirtyRef.current = true;
    setDraft((old) => (old ? { ...old, tun_enabled: false } : old));
    setDirty(true);
    setSaveError(null);
    const revision = draftRevision.current;
    connectRevision.current = revision;
    void persistDraft(next, revision);
  }, [persistDraft]);

  const applyMode = useCallback((mode: Settings["backend"]) => {
    const current = dataRef.current;
    if (!current || saveRef.current || busyRef.current) return;
    const base = dirtyRef.current && draftRef.current ? draftRef.current : current.settings;
    const next = { ...base, backend: mode };
    draftRevision.current++;
    dirtyRef.current = true;
    setDraft((old) => (old ? { ...old, backend: mode } : old));
    setDirty(true);
    setSaveError(null);
    void persistDraft(next, draftRevision.current);
  }, [persistDraft]);

  const finishSettings = useCallback(() => {
    if (saveRef.current || busyRef.current === "save") return;
    const currentDraft = draftRef.current;
    if (!currentDraft) return;
    if (validation || saveError) return;
    if (!dirtyRef.current) {
      setSettingsPanel(-1);
      setPage("dashboard");
      return;
    }
    const revision = draftRevision.current;
    void persistDraft(currentDraft, revision).then((saved) => {
      if (!saved) return;
      setSettingsPanel(-1);
      setPage("dashboard");
    });
  }, [persistDraft, saveError, validation]);

  const nativeDesktop = isTauri && data?.mobile === false;
  useEffect(() => {
    if (!nativeDesktop) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void deferWindowClose(() => {
      if (!active || (!dirtyRef.current && !saveRef.current)) return false;
      setClosePending(true);
      return true;
    }).then((cleanup) => {
      if (active) unlisten = cleanup;
      else cleanup();
    }).catch((error) => showToast("error", errorText(error)));
    return () => {
      active = false;
      unlisten?.();
    };
  }, [nativeDesktop, showToast]);

  useEffect(() => {
    if (!closePending) return;
    if (saveError || validation) {
      setClosePending(false);
      setPage("settings");
      return;
    }
    if (busy === "save" || saveRef.current) return;
    if (dirty) {
      const currentDraft = draftRef.current;
      if (currentDraft) void persistDraft(currentDraft, draftRevision.current);
      return;
    }
    setClosePending(false);
    void closeWindow().catch((error) => showToast("error", errorText(error)));
  }, [busy, closePending, dirty, persistDraft, saveError, showToast, validation]);

  const clearLogs = useCallback(async () => {
    try {
      await backend.clearLogs();
      showToast("ok", t("toast.cleared"));
      await refresh();
    } catch (error) {
      showToast("error", errorText(error));
    }
  }, [refresh, showToast, t]);

  const openConfig = useCallback(async () => {
    try {
      await backend.openConfig();
    } catch (error) {
      showToast("error", errorText(error));
    }
  }, [showToast]);

  if (!data) {
    return (
      <div className="app app-compact app-boot">
        <div className="boot-card">
          {fatal ? (
            <>
              <span className="boot-icon" data-tone="bad">
                <Icon name="alert" size={22} />
              </span>
              <h1>{t("fatal.title")}</h1>
              <p>{fatal}</p>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => void refresh()}
              >
                {t("retry")}
              </button>
            </>
          ) : (
            <>
              <span className="boot-spinner">
                <Spinner size={30} />
              </span>
              <p>{t("loading")}</p>
            </>
          )}
        </div>
      </div>
    );
  }

  const info = engineInfo(data);


  return (
    <div
      className={`app app-compact${
        data.mobile ? " app-mobile" : " app-desktop"
      }`}
    >
      {!data.mobile && !data.demo && (
        <Titlebar
          t={t}
          version={data.version}
          demo={data.demo}
          state={info.state}
        />
      )}

      <div className="app-body">
        <main className="main">
          {page === "logs" && <header className="bar">
            <button onClick={()=>setPage("dashboard")}>{t("action.done")}</button><strong>{tr("Logs")}</strong>
          </header>}
          <div
            className={`page-body${page === "logs" ? " page-body-logs" : ""}`}
          >
            {adminDeclined && (
              <section className="card admin-notice" role="alert">
                <strong>{tr("Administrator approval was declined")}</strong>
                <p>{tr("System Tunnel needs administrator approval, so nothing connected and your traffic is not routed through the VPN. Your current connection, if any, is unchanged.")}</p>
                <div className="admin-notice-actions">
                  <button onClick={() => void start()}>{tr("Try again")}</button>
                  <button onClick={connectWithoutTun}>{tr("Connect without System Tunnel")}</button>
                </div>
              </section>
            )}
            <div hidden={page !== "dashboard"}>
              <Dashboard
                visible={page === "dashboard"}
                rotate={rotate}
                t={t}
                data={data}
                busy={busy}
                settingsPending={dirty}
                onMode={(mode) => applyMode(mode)}
                exit={exit}
                exitError={exitError}
                onStart={() => void start()}
                onStop={() => void stop()}
                onPause={controlVpn}
                onReconnect={() => void reconnect()}
                onNewConnection={() => { setSettingsPanel(0); setPage("settings"); }}
                onTest={() => void test()}
                onOpenSettings={() => {setSettingsPanel(-1);setPage("settings");}}
                onBypass={() => {setSettingsPanel(7);setPage("settings");}}
                onOpenLogs={() => setPage("logs")}
                onCopied={handleCopied}
              />
            </div>
            {page === "settings" && draft && (
              <SettingsPage
                onConnectAfterSave={()=>{connectRevision.current=draftRevision.current;}}
                initialPanel={settingsPanel}
                onDone={finishSettings}
                onLogs={()=>setPage("logs")}
                t={t}
                data={data}
                draft={draft}
                dirty={dirty}
                busy={busy}
                onPatch={patch}
                saveError={saveError || validation || null}
                onDiscard={discard}
                onOpenConfig={() => void openConfig()}
                onCopied={handleCopied}
                rotation={{ enabled: rotate, change: value => {
                  setRotate(value);
                  savePreference("rotation", value);
                } }}
                theme={theme}
                onTheme={changeTheme}
                language={language}
                onLanguage={setLanguage}
              />
            )}
            {page === "logs" && (
              <LogsPage
                t={t}
                logs={data.logs}
                onClear={() => void clearLogs()}
                onCopied={handleCopied}
              />
            )}
          </div>
        </main>
      </div>

      <UpdateNotice
        version={data.version}
        demo={data.demo}
        onOpenUpdates={() => {
          setSettingsPanel(8);
          setPage("settings");
        }}
      />

      {toast && (
        <div className="toast-wrap" key={toast.id}>
          <Toast kind={toast.kind} text={toast.text} />
        </div>
      )}
    </div>
  );
}
