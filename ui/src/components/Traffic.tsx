import { ConfirmAction } from "./ui";
import type { ExitLocation } from "../countries";
import { native } from "./Services";
import { useEffect, useRef, useState } from "react";
import type { Busy, ExitCheck, UiState, Counters, LinkInfo } from "../types";
import { Icon } from "../icons";
import { backend } from "../bridge";
import {
  day,
  delta,
  sampleCounters,
  empty,
  initial,
  period,
  size,
  sum,
  updateStreams,
} from "../traffic";
import type { History, Reading } from "../traffic";

function readHistory(key: string): History {
  try {
    const data = JSON.parse(localStorage.getItem(key) || "{}");
    if (
      data &&
      Object.values(data).every(
        (v) =>
          v &&
          typeof v === "object" &&
          ["rx", "tx", "packets", "dropped"].every((k) =>
            Number.isFinite(Reflect.get(v, k)),
          ),
      )
    )
      return data;
  } catch {
    /* Storage may be disabled in the webview. */
  }
  return {};
}

function Tabs({
  names,
  value,
  select,
}: {
  names: string[];
  value: string;
  select: (value: string) => void;
}) {
  return (
    <div className="tabs">
      {names.map((name) => (
        <button
          key={name}
          aria-pressed={name === value}
          onClick={() => select(name)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}

function Streams({ data, session }: { data: UiState; session: string }) {
  const [log, setLog] = useState(initial);
  const [tab, setTab] = useState("Active");
  const [open, setOpen] = useState(false);
  useEffect(() => {
    setLog(initial);
    setOpen(false);
  }, [session]);
  useEffect(() => {
    if (session && data.streams) {
      const now = Date.now();
      setLog((old) => updateStreams(old, data.streams!, now));
    }
  }, [session, data.streams]);
  const rows = tab === "Active" ? log.active : log.completed;
  return (
    <>
      <h2>Streams</h2>
      <div className="tabs">
        {["Active", "Completed"].map((name) => (
          <button
            key={name}
            aria-pressed={name === tab}
            onClick={() => {
              setOpen(false);
              setTab(name);
            }}
          >
            {name === "Active" ? log.active.length : log.count} {name}
          </button>
        ))}
      </div>
      {!rows.length && (
        <div className="line">
          <i>
            <Icon name="activity" size={18} />
          </i>
          <div>
            <strong>
              {session && !data.streams
                ? "Stream counters unavailable"
                : "No " + tab.toLowerCase() + " streams"}
            </strong>
            <small>Sampled local proxy connections</small>
          </div>
        </div>
      )}
      {rows.slice(0, open ? 32 : 2).map((item) => (
        <div className="line" key={item.id + "-" + item.start}>
          <i className="stream">
            <Icon name="activity" size={18} />
          </i>
          <div>
            <strong>{new Date(item.start).toLocaleTimeString("en-GB")}</strong>
            <small>SOCKS5 · {item.end ? "Completed" : "Active"}</small>
          </div>
          <span>
            {Math.floor(((item.end ?? Date.now()) - item.start) / 1000)} s
          </span>
        </div>
      ))}
      {rows.length > 2 && (
        <button className="line link" onClick={() => setOpen(!open)}>
          {open ? "Show fewer" : "View recent streams"}
        </button>
      )}
    </>
  );
}

function Chart({
  down,
  up = [],
  label,
}: {
  down: number[];
  up?: number[];
  label: string;
}) {
  const peak = Math.max(1, ...down, ...up);
  const path = (values: number[]) =>
    values
      .map((v, i) =>
        [316 - (values.length - 1 - i) * 6.5, 79 - (75 * v) / peak].join(","),
      )
      .join(" ");
  return (
    <svg
      viewBox="0 0 320 84"
      preserveAspectRatio="none"
      role="img"
      aria-label={label}
    >
      {up.length === 1 && (
        <circle cx="316" cy={79 - (75 * up[0]) / peak} r="2" fill="#06ae93" />
      )}
      {up.length > 1 && (
        <polyline
          points={path(up)}
          fill="none"
          stroke="#06ae93"
          vectorEffect="non-scaling-stroke"
          strokeWidth="1.6"
        />
      )}
      {down.map((v, i) => (
        <rect
          key={i}
          x={314 - (down.length - 1 - i) * 6.5}
          y={79 - (75 * v) / peak}
          width="3.5"
          height={Math.max(1, (75 * v) / peak)}
          rx="1.5"
          fill="#14bedb"
        />
      ))}
    </svg>
  );
}

function hasStats(link: LinkInfo): link is LinkInfo & Counters {
  return (
    link.rx !== undefined && link.tx !== undefined && link.packets !== undefined
  );
}

export function Traffic({
  data,
  connected,
  exit,
  location,
  busy,
  onTest,
  route,
  onBypass,
}: {
  data: UiState;
  connected: boolean;
  exit: ExitCheck | null;
  location: ExitLocation | null;
  busy: Busy;
  onTest: () => void;
  route: string;
  onBypass: () => void;
}) {
  const [tab, setTab] = useState("Usage");
  const [range, setRange] = useState("Today");
  const [expanded, setExpanded] = useState("");
  const [monitor, setMonitor] = useState("");
  const [points, setPoints] = useState<NonNullable<ReturnType<typeof delta>>[]>(
    [],
  );
  const [latency, setLatency] = useState<number[]>([]);
  const [loss, setLoss] = useState<boolean[]>([]);
  const [speed, setSpeed] = useState<number | null>(null);
  const [testing, setTesting] = useState("");
  const [error, setError] = useState("");
  const [total, setTotal] = useState(empty);
  const [showTotals, setShowTotals] = useState(false);
  const storageKey = data.demo ? "duru-vpn.demo.v1" : "duru-vpn.history.v1";
  const [history, setHistory] = useState<History>(() =>
    readHistory(storageKey),
  );
  const previous = useRef<Reading | null>(null);
  const generation = useRef(0);
  const session = connected
    ? [
        data.snapshot?.pid,
        data.snapshot?.started_at,
        data.snapshot?.backend,
        data.snapshot?.auto_route,
      ].join("/")
    : "";
  const links = data.network?.interfaces ?? [];
  const preferred = links.find((item) => item.name === monitor);
  const network = preferred && hasStats(preferred) ? preferred : data.network;
  const exitEngine =
    data.settings.backend === "chain"
      ? data.settings.chain.at(-1)
      : (data.snapshot?.backend ?? data.settings.backend);
  const udp =
    exitEngine === "proton" ||
    (exitEngine === "aether" &&
      (data.snapshot?.aether_mode ?? data.settings.aether_mode) !==
        "aether-tor");
  useEffect(() => {
    previous.current = null;
    setPoints([]);
    setTotal(empty);
    setLatency([]);
    setLoss([]);
    setSpeed(null);
    setTesting("");
    setError("");
    generation.current++;
  }, [session]);
  useEffect(() => {
    if (connected && exit)
      setLatency((list) => [...list.slice(-39), exit.latency_ms]);
  }, [exit, connected]);
  useEffect(() => {
    if (location && connected)
      setLatency((list) => [...list.slice(-47), location.latency_ms]);
  }, [location, connected]);
  useEffect(() => {
    if (data.trafficPaused || tab !== "Latency" || !session || data.demo) return;
    let cancelled = false;
    let timer = 0;
    async function tick() {
      if (document.visibilityState !== "hidden") {
        try {
          const result = await native<ExitLocation>("exit_location");
          if (!cancelled)
            setLatency((list) => [...list.slice(-47), result.latency_ms]);
        } catch {
          /* Failed measurements are not zero latency. */
        }
      }
      if (!cancelled) timer = window.setTimeout(tick, 6000);
    }
    void tick();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [tab, session, data.demo, data.trafficPaused]);
  useEffect(() => {
    if (data.trafficPaused) { previous.current = null; return; }
    const next =
      network && session ? { ...network, at: performance.now() } : null;
    const {
      baseline,
      point: sample,
      reset,
    } = sampleCounters(previous.current, next);
    previous.current = baseline;
    if (reset) setPoints([]);
    if (!sample) return;
    setPoints((list) => [
      ...list.filter((p) => p.at > sample.at - 300000).slice(-299),
      sample,
    ]);
    setTotal((value) => sum(value, sample));
    const key = day(new Date());
    if (sample.rx || sample.tx || sample.packets || sample.dropped) {
      setHistory((old) => ({ ...old, [key]: sum(old[key] ?? empty, sample) }));
    }
  }, [network, session, data.trafficPaused]);
  useEffect(() => {
    try {
      localStorage.setItem(storageKey, JSON.stringify(history));
    } catch {
      /* Keep live totals. */
    }
  }, [storageKey, history]);
  async function run(test: string) {
    const epoch = generation.current;
    setTesting(test);
    setError("");
    try {
      if (test === "Loss") {
        const result = await backend.lossCheck();
        if (generation.current === epoch) setLoss(result);
      } else {
        const result = await backend.speedCheck();
        if (generation.current === epoch) setSpeed(result);
      }
    } catch (e) {
      if (generation.current === epoch) setError(String(e));
    } finally {
      if (generation.current === epoch) setTesting("");
    }
  }
  const current = network ? points.at(-1) : undefined;
  const recent = network ? points.slice(-48) : [];
  const down =
    tab === "Latency"
      ? latency
      : tab === "Loss"
        ? loss.map((ok) => (ok ? 0 : 1))
        : recent.map((p) => (tab === "Packets" ? p.perSecond : p.down));
  const up = tab === "Usage" ? recent.map((p) => p.up) : [];
  const label =
    tab === "Latency"
      ? latency.at(-1) + " ms"
      : tab === "Loss"
        ? ((100 * loss.filter((ok) => !ok).length) / loss.length).toFixed(0) +
          "% missed"
        : tab === "Packets"
          ? current?.perSecond + " packets/s"
          : current
            ? "↓ " + size(current.down) + "/s   ↑ " + size(current.up) + "/s"
            : "";
  const disabled = !!data.trafficPaused || !connected || busy !== null || !!testing;
  const bypass = data.mobile ? data.settings.bypass_apps : data.settings.bypass;
  const stats =
    range === "Session"
      ? total
      : range === "5 min"
        ? points.reduce(sum, empty)
        : period(history, range, new Date());
  return (
    <>
      <Tabs
        names={["Usage", "Latency", "Loss", "Packets", "Bypass"]}
        value={tab}
        select={setTab}
      />
      <div className="graph">
        {tab === "Bypass" ? (
          <div className="bypass-tab">
            <strong>
              {data.mobile
                ? data.settings.bypass_mode === "only"
                  ? "VPN-only apps"
                  : "Bypassed apps"
                : "Bypass ranges"}
            </strong>
            <span>
              {bypass.length
                ? `${bypass.length} configured`
                : "None configured"}
            </span>
            <button className="manage" onClick={onBypass}>
              {data.mobile ? "Manage app bypass" : "Manage exclusions"} (
              {bypass.length}) ›
            </button>
          </div>
        ) : data.trafficPaused ? (
          "Traffic paused · Session totals preserved"
        ) : connected && tab === "Packets" && network?.packetStats === false ? (
          "Packet counters unavailable on this device"
        ) : down.length ? (
          <>
            <Chart down={down} up={up} label={label} />
            <small>{label}</small>
          </>
        ) : !connected ? (
          "Connect to see live statistics"
        ) : tab === "Latency" ? (
          "Measuring exit latency…"
        ) : tab === "Loss" ? (
          udp ? (
            "Run a UDP loss test below"
          ) : (
            "UDP testing requires an Aether or Proton exit"
          )
        ) : network ? (
          "Collecting traffic samples…"
        ) : (
          "Interface counters unavailable"
        )}
      </div>
      {tab === "Loss" && udp && (
        <button
          className="line"
          disabled={disabled}
          onClick={() => void run("Loss")}
        >
          <i>
            <Icon name="activity" size={18} />
          </i>
          <div>
            <strong>{testing === "Loss" ? "Testing…" : "Test UDP loss"}</strong>
            <small>10 DNS probes via the tunnel to 1.1.1.1</small>
          </div>
          <span>{loss.length ? label : "Run"}</span>
        </button>
      )}
      {links.map((link) => (
        <div key={link.name}>
          <button
            className="line"
            onClick={() => setExpanded(expanded === link.name ? "" : link.name)}
            aria-expanded={expanded === link.name}
          >
            <i className={"round " + (link.primary ? "primary" : "secondary")}>
              <Icon
                name={link.label === "Wi-Fi" ? "wifi" : "signal"}
                size={22}
              />
            </i>
            <div>
              <strong>{link.label}</strong>
              <small>
                {link.primary ? "Primary" : "Secondary"} · {link.name}
              </small>
            </div>
            <span>
              {network?.name === link.name && current
                ? size(current.down) + "/s"
                : link.metered
                  ? "Metered"
                  : link.validated === false
                    ? "Unverified"
                    : "Details"}
            </span>
            <Icon name="chevronRight" size={15} />
          </button>
          {expanded === link.name && (
            <div className="link-detail">
              {hasStats(link) ? (
                <>
                  <p>
                    Since interface start · ↓ {size(link.rx)} · ↑{" "}
                    {size(link.tx)} · {link.dropped ?? 0} dropped
                  </p>
                  <button
                    className="manage"
                    onClick={() =>
                      setMonitor(monitor === link.name ? "" : link.name)
                    }
                  >
                    {monitor === link.name
                      ? "Monitor default interface"
                      : "Monitor " + link.name}
                  </button>
                </>
              ) : (
                <p>
                  {link.metered ? "Metered" : "Unmetered"} ·{" "}
                  {link.validated
                    ? "Internet validated"
                    : "Validation unavailable"}
                  . Android reports device totals.
                </p>
              )}
            </div>
          )}
        </div>
      ))}
      <button className="line" onClick={onTest} disabled={disabled}>
        <i>
          <Icon name="globe" size={19} />
        </i>
        <div>
          <strong>Check exit latency</strong>
          <small>
            {connected && (exit || location)
              ? (exit?.ip ?? location?.ip)
              : route}
          </small>
        </div>
        <span>
          {busy === "test"
            ? "Testing…"
            : connected && latency.length
              ? latency.at(-1) + " ms"
              : "—"}
        </span>
      </button>
      <Streams session={session} data={data} />
      <button
        className="line"
        disabled={disabled}
        onClick={() => void run("Speed")}
      >
        <i>
          <Icon name="zap" size={18} />
        </i>
        <div>
          <strong>
            {testing === "Speed" ? "Testing download…" : "Test download speed"}
          </strong>
          <small>1 MB via the tunnel from Cloudflare</small>
        </div>
        <span>{speed ? speed.toFixed(2) + " Mbps" : "—"}</span>
      </button>
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
      <h2>Statistics</h2>
      <Tabs
        names={["Today", "Week", "Month", "All time"]}
        value={range}
        select={setRange}
      />
      <button
        className="line"
        onClick={() => setShowTotals(!showTotals)}
        aria-expanded={showTotals}
      >
        <i>
          <Icon name="activity" size={19} />
        </i>
        <div>
          <strong>Interface traffic</strong>
          <small>
            {network?.name ?? "Counters unavailable"} · observed while connected
          </small>
        </div>
        <span>{size(stats.rx + stats.tx)}</span>
        <Icon name="chevronRight" size={15} />
      </button>
      {showTotals && (
        <div className="link-detail">
          <Tabs names={["5 min", "Session"]} value={range} select={setRange} />
          <p>
            ↓ {size(stats.rx)} · ↑ {size(stats.tx)} · {stats.packets} packets
          </p>
          <p>
            Includes all traffic on the monitored interface. History contains
            daily totals only.
          </p>
          <ConfirmAction label="Clear history" className="manage"
            message="Clear daily traffic history?" onConfirm={() => setHistory({})} />
        </div>
      )}
    </>
  );
}
