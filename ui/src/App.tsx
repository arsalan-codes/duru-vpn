import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { backend } from "./bridge";
import { MobileNav } from "./components/MobileNav";
import { Titlebar } from "./components/Titlebar";
import { Spinner, Toast } from "./components/ui";
import { engineInfo, errorText, stateLabel } from "./format";
import { Icon } from "./icons";
import { initialLang, makeT } from "./i18n";
import type { Key, Lang } from "./i18n";
import { Dashboard } from "./pages/Dashboard";
import { LogsPage } from "./pages/Logs";
import { SettingsPage } from "./pages/Settings";
import type { Busy, ExitCheck, Page, Settings, UiState } from "./types";

type ToastKind = "ok" | "error" | "info";

const titles: Record<Page, [Key, Key]> = {
  dashboard: ["header.dashboard.title", "header.dashboard.sub"],
  settings: ["header.settings.title", "header.settings.sub"],
  logs: ["header.logs.title", "header.logs.sub"],
};

export default function App() {
  const [lang, setLang] = useState<Lang>(() => {
    const param = new URLSearchParams(window.location.search).get("lang");
    return param === "en" || param === "fa" ? param : initialLang();
  });
  const t = useMemo(() => makeT(lang), [lang]);

  const [data, setData] = useState<UiState | null>(null);
  const [fatal, setFatal] = useState<string | null>(null);
  const [page, setPage] = useState<Page>(() => {
    const hash = window.location.hash.replace("#", "");
    return hash === "settings" || hash === "logs" ? hash : "dashboard";
  });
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

  const dirtyRef = useRef(false);
  const toastTimer = useRef<number | undefined>(undefined);
  const actionSeq = useRef(0);

  useEffect(() => {
    document.documentElement.lang = lang;
    document.documentElement.dir = lang === "fa" ? "rtl" : "ltr";
    localStorage.setItem("torbor.lang", lang);
  }, [lang]);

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
    setData(next);
    setFatal(null);
    setDraft((current) =>
      dirtyRef.current && current ? current : next.settings,
    );
  }, []);

  const refresh = useCallback(async () => {
    try {
      applyState(await backend.getState());
    } catch (error) {
      setFatal(errorText(error));
    }
  }, [applyState]);

  useEffect(() => {
    let alive = true;
    let timer = 0;

    const tick = async () => {
      try {
        const next = await backend.getState();
        if (alive) applyState(next);
      } catch (error) {
        if (alive) setFatal(errorText(error));
      } finally {
        if (alive) timer = window.setTimeout(() => void tick(), 1200);
      }
    };

    void tick();
    return () => {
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
    const seq = ++actionSeq.current;
    setBusy("start");
    try {
      await backend.startEngine();
      if (actionSeq.current !== seq) return;
      showToast("ok", t("toast.started"));
      await refresh();
    } catch (error) {
      if (actionSeq.current === seq) showToast("error", errorText(error));
    } finally {
      setBusy((current) =>
        current === "start" && actionSeq.current === seq ? null : current,
      );
    }
  }, [refresh, showToast, t]);

  const stop = useCallback(async () => {
    const seq = ++actionSeq.current;
    setBusy("stop");
    try {
      await backend.stopEngine();
      if (actionSeq.current !== seq) return;
      setExit(null);
      setExitError(null);
      showToast("ok", t("toast.stopped"));
      await refresh();
    } catch (error) {
      if (actionSeq.current === seq) showToast("error", errorText(error));
    } finally {
      setBusy((current) =>
        current === "stop" && actionSeq.current === seq ? null : current,
      );
    }
  }, [refresh, showToast, t]);

  const test = useCallback(async () => {
    const seq = ++actionSeq.current;
    setBusy("test");
    setExitError(null);
    try {
      const result = await backend.exitCheck();
      if (actionSeq.current !== seq) return;
      setExit(result);
      const backendKind = data?.snapshot?.backend || data?.settings.backend;
      const aetherMode =
        data?.snapshot?.aether_mode || data?.settings.aether_mode;
      const endsInTor = !(
        backendKind === "aether" && aetherMode !== "aether-tor"
      );
      if (endsInTor) {
        showToast(
          result.is_tor ? "ok" : "error",
          result.is_tor ? t("toast.exitOk") : t("toast.exitBad"),
        );
      } else {
        showToast("ok", t("toast.exitWarpOk"));
      }
    } catch (error) {
      if (actionSeq.current !== seq) return;
      setExitError(errorText(error));
      showToast("error", t("exit.failed"));
    } finally {
      setBusy((current) =>
        current === "test" && actionSeq.current === seq ? null : current,
      );
    }
  }, [data, showToast, t]);

  const patch = useCallback((value: Partial<Settings>) => {
    setDraft((current) => (current ? { ...current, ...value } : current));
    setDirty(true);
    dirtyRef.current = true;
  }, []);

  const reset = useCallback(() => {
    if (!data) return;
    setDraft(data.settings);
    setDirty(false);
    dirtyRef.current = false;
  }, [data]);

  const save = useCallback(async () => {
    if (!draft) return;
    // Invalidate any in-flight start/stop/test continuation before taking
    // over the engine for a save/restart.
    actionSeq.current += 1;
    setBusy("save");
    try {
      await backend.saveSettings(draft);
      dirtyRef.current = false;
      setDirty(false);
      if (data && engineInfo(data).active) {
        try {
          await backend.stopEngine();
          await backend.startEngine();
        } catch (error) {
          showToast(
            "error",
            `${t("toast.restartFailed")} — ${errorText(error)}`,
          );
          await refresh();
          return;
        }
        setExit(null);
        setExitError(null);
        showToast("ok", t("toast.restarted"));
      } else {
        showToast("ok", t("toast.saved"));
      }
      await refresh();
    } catch (error) {
      showToast("error", errorText(error));
    } finally {
      setBusy((current) => (current === "save" ? null : current));
    }
  }, [data, draft, refresh, showToast, t]);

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
  const [title, subtitle] = titles[page];

  return (
    <div
      className={`app app-compact${
        data.mobile ? " app-mobile" : " app-desktop"
      }`}
    >
      {!data.mobile && (
        <Titlebar
          t={t}
          version={data.version}
          demo={data.demo}
          state={info.state}
        />
      )}

      <div className="app-body">
        <main className="main">
          <header className="page-head">
            <div className="page-head-copy">
              <h1>{t(title)}</h1>
              <p>{t(subtitle)}</p>
            </div>
            <div className="page-head-actions">
              {page !== "dashboard" && (
                <span className="head-state" data-state={info.state}>
                  <span className="live-dot" data-state={info.state} />
                  {stateLabel(t, info.state)}
                </span>
              )}
            </div>
          </header>

          <div
            className={`page-body${page === "logs" ? " page-body-logs" : ""}`}
          >
            {page === "dashboard" && (
              <Dashboard
                t={t}
                data={data}
                busy={busy}
                exit={exit}
                exitError={exitError}
                onStart={() => void start()}
                onStop={() => void stop()}
                onTest={() => void test()}
                onOpenSettings={() => setPage("settings")}
                onOpenLogs={() => setPage("logs")}
                onCopied={handleCopied}
              />
            )}
            {page === "settings" && draft && (
              <SettingsPage
                t={t}
                data={data}
                draft={draft}
                dirty={dirty}
                busy={busy}
                onPatch={patch}
                onSave={() => void save()}
                onReset={reset}
                onOpenConfig={() => void openConfig()}
                onCopied={handleCopied}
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

      <MobileNav
        t={t}
        lang={lang}
        page={page}
        onNavigate={setPage}
        onLang={setLang}
      />

      {toast && (
        <div className="toast-wrap" key={toast.id}>
          <Toast kind={toast.kind} text={toast.text} />
        </div>
      )}
    </div>
  );
}
