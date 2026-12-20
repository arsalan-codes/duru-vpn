import { useEffect, useMemo, useRef, useState } from "react";
import { copyText, parseLogLine } from "../format";
import { Icon } from "../icons";
import type { Translate } from "../i18n";
import { LogLines } from "../components/LogView";

type Level = "all" | "info" | "warn" | "error";

export function LogsPage({
  t,
  logs,
  onClear,
  onCopied,
}: {
  t: Translate;
  logs: string[];
  onClear: () => void;
  onCopied: (ok: boolean) => void;
}) {
  const [query, setQuery] = useState("");
  const [level, setLevel] = useState<Level>("all");
  const [follow, setFollow] = useState(true);
  const bodyRef = useRef<HTMLDivElement>(null);

  const counts = useMemo(() => {
    const result = { all: logs.length, info: 0, warn: 0, error: 0 };
    for (const line of logs) {
      const value = parseLogLine(line).level;
      if (value === "INFO") result.info += 1;
      else if (value === "WARN") result.warn += 1;
      else if (value === "ERROR") result.error += 1;
    }
    return result;
  }, [logs]);

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return logs.filter((line) => {
      if (level !== "all") {
        const value = parseLogLine(line).level?.toLowerCase();
        if (value !== level) return false;
      }
      return !needle || line.toLowerCase().includes(needle);
    });
  }, [logs, level, query]);

  useEffect(() => {
    if (!follow) return;
    const body = bodyRef.current;
    if (body) body.scrollTop = body.scrollHeight;
  }, [filtered.length, filtered.at(-1), follow]);

  const clear = () => {
    setQuery("");
    onClear();
  };

  const copy = async () => {
    const ok = await copyText(filtered.join("\n"));
    onCopied(ok);
  };

  const levels: Array<{ value: Level; label: string; count: number }> = [
    { value: "all", label: t("logs.all"), count: counts.all },
    { value: "info", label: t("logs.info"), count: counts.info },
    { value: "warn", label: t("logs.warn"), count: counts.warn },
    { value: "error", label: t("logs.error"), count: counts.error },
  ];

  return (
    <div className="logs-page">
      <div className="logs-toolbar">
        <div className="search">
          <Icon name="search" size={14} />
          <input
            type="text"
            value={query}
            spellCheck={false}
            placeholder={t("logs.search")}
            aria-label={t("logs.search")}
            onChange={(event) => setQuery(event.target.value)}
          />
          {query && (
            <button
              type="button"
              className="search-clear"
              aria-label={t("action.clear")}
              onClick={() => setQuery("")}
            >
              <Icon name="x" size={12} />
            </button>
          )}
        </div>

        <div className="level-chips" role="group">
          {levels.map((item) => (
            <button
              key={item.value}
              type="button"
              className="level-chip"
              data-active={level === item.value}
              onClick={() => setLevel(item.value)}
            >
              {item.label}
              <span>{item.count}</span>
            </button>
          ))}
        </div>

        <div className="toolbar-spacer" />

        <button
          type="button"
          className="toggle"
          data-on={follow}
          aria-pressed={follow}
          onClick={() => setFollow((value) => !value)}
        >
          <span className="toggle-dot" />
          {t("logs.follow")}
        </button>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={() => void copy()}
          disabled={filtered.length === 0}
        >
          <Icon name="copy" size={14} />
          {t("action.copy")}
        </button>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={clear}
          disabled={logs.length === 0}
        >
          <Icon name="trash" size={14} />
          {t("action.clear")}
        </button>
      </div>

      <section className="log-panel">
        <header className="log-panel-head">
          <span className="log-dots" aria-hidden="true">
            <i />
            <i />
            <i />
          </span>
          <span className="log-panel-title">duru-vpn core</span>
          <span className="log-count">
            {t("logs.count", { n: filtered.length })}
          </span>
          <span className="toolbar-spacer" />
          <span className="follow-state" data-on={follow}>
            <span />
            {t("logs.follow")}
          </span>
        </header>
        <div
          className="log-body"
          ref={bodyRef}
          onScroll={() => {
            const body = bodyRef.current;
            if (!body) return;
            const atBottom =
              body.scrollHeight - body.scrollTop - body.clientHeight < 28;
            if (atBottom !== follow) setFollow(atBottom);
          }}
        >
          <LogLines
            lines={filtered}
            empty={logs.length === 0 ? t("logs.empty") : t("logs.noMatch")}
          />
        </div>
      </section>

      <p className="logs-note">
        <Icon name="info" size={13} />
        {t("logs.note")}
      </p>
    </div>
  );
}
