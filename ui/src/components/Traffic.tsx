import { nextGraph, rotationMs } from "../privacy";
import { ConfirmAction } from "./ui";
import type { ExitLocation } from "../countries";
import { LossChart, NetworkChart } from "./NetworkChart";
import { useEffect, useRef, useState } from "react";
import type { Busy, ExitCheck, UiState } from "../types";
import { Icon } from "../icons";
import { backend } from "../bridge";
import { lossUnavailableMessage } from "../platform";
import { language, translate as t, tr } from "../i18n";
import {
  day,
  hasStats,
  lossSummary,
  MAX_SAMPLE_MS,
  sampleCounters,
  empty,
  initial,
  period,
  size,
  sum,
  updateStreams,
} from "../traffic";
import type { History, Reading, PlotPoint, TrafficPoint } from "../traffic";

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
  names: Array<{ value: string; label: string }>;
  value: string;
  select: (value: string) => void;
}) {
  return (
    <div className="tabs">
      {names.map((item) => (
        <button
          key={item.value}
          aria-pressed={item.value === value}
          onClick={() => select(item.value)}
        >
          {item.label}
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
      <h2>{tr("Streams")}</h2>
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
            {name === "Active" ? tr("{n} Active", { n: log.active.length }) : tr("{n} Completed", { n: log.count })}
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
                ? tr("Stream counters unavailable")
                : tab === "Active" ? tr("No active streams") : tr("No completed streams")}
            </strong>
            <small>{tr("Sampled local proxy connections")}</small>
          </div>
        </div>
      )}
      {rows.slice(0, open ? 32 : 2).map((item) => (
        <div className="line" key={item.id + "-" + item.start}>
          <i className="stream">
            <Icon name="activity" size={18} />
          </i>
          <div>
            <strong>{new Date(item.start).toLocaleTimeString(language() === "fa" ? "fa-IR" : "en-GB")}</strong>
            <small>{item.end ? tr("SOCKS5 · Completed") : tr("SOCKS5 · Active")}</small>
          </div>
          <span>
            {tr("{n} s", { n: Math.floor(((item.end ?? Date.now()) - item.start) / 1000) })}
          </span>
        </div>
      ))}
      {rows.length > 2 && (
        <button className="line link" onClick={() => setOpen(!open)}>
          {open ? tr("Show fewer") : tr("View recent streams")}
        </button>
      )}
    </>
  );
}

export function Traffic({
  onLatencyOpen,
  rotate,
  traceFailed,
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
  rotate: boolean;
  onLatencyOpen: (active: boolean) => void;
  traceFailed: boolean;
  connected: boolean;
  exit: ExitCheck | null;
  location: ExitLocation | null;
  busy: Busy;
  onTest: () => void;
  route: string;
  onBypass: () => void;
}) {
  const [tab, setTab] = useState("Usage");
  const [interaction, setInteraction] = useState(0);
  const [inspecting, setInspecting] = useState(false);
  const [range, setRange] = useState("Today");
  const [expanded, setExpanded] = useState("");
  const [monitor, setMonitor] = useState("");
  const [points, setPoints] = useState<TrafficPoint[]>([]);
  const [latency, setLatency] = useState<PlotPoint[]>([]);
  const [source, setSource] = useState("");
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
  const available = network && network.available !== false;
  const scope = network?.tunnel ? tr("VPN tunnel") : network?.name ?? tr("Interface");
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
    setSource("");
    setTotal(empty);
    setLatency([]);
    setLoss([]);
    setSpeed(null);
    setTesting("");
    setError("");
    generation.current++;
  }, [session]);
  const trace = data.demo ? exit : location;
  useEffect(() => {
    if (data.trafficPaused) {
      setLatency([]);
    } else if (trace && connected) {
      const now = performance.now();
      setLatency(list => [...list.filter(p => now - p.at <= 60000), { at: now, value: trace.latency_ms }]);
    }
  }, [trace, connected, data.trafficPaused]);

  useEffect(() => {
    if (data.trafficPaused) {
      previous.current = null;
      generation.current++;
      setTesting("");
      return;
    }
    const next = available && session
      ? { ...network, at: network.sampledAt ?? performance.now() } : null;
    const { baseline, point: sample, reset } = sampleCounters(previous.current, next);
    previous.current = baseline;
    if (reset) {
      setSource(next?.name ?? "");
      setPoints([]);
    }
    if (!sample) return;
    setPoints((list) => [
      ...list.filter(p => p.at - p.seconds * 1000 >= sample.at - 300000),
      ...(sample.seconds <= 300 ? [sample] : []),
    ]);
    setTotal((value) => sum(value, sample));
    const key = day(new Date());
    if (sample.rx || sample.tx || sample.packets || sample.dropped) {
      setHistory((old) => ({ ...old, [key]: sum(old[key] ?? empty, sample) }));
    }
  }, [available, network, session, data.trafficPaused]);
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
  const last = available && network.name === source ? points.at(-1) : undefined;
  const current = last && last.seconds * 1000 <= MAX_SAMPLE_MS && !data.trafficPaused ? last : undefined;
  const now = performance.now();
  const lossPercent = lossSummary(loss).percent;
  const hasCounters = !!available;
  const hasPackets = network?.packetStats !== false;
  const hasLoss = udp && loss.length > 0;
  useEffect(() => { onLatencyOpen(tab === "Latency"); }, [tab, onLatencyOpen]);
  useEffect(() => {
    if (!rotate || !session || data.trafficPaused || inspecting || testing || tab === "Bypass") return;
    let timer = 0;
    function schedule() {
      window.clearTimeout(timer);
      if (document.hidden) return;
      timer = window.setTimeout(() => {
        setTab(nextGraph(tab, hasCounters, hasPackets, hasLoss));
      }, rotationMs);
    }
    schedule();
    document.addEventListener("visibilitychange", schedule);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
    };
  }, [rotate, session, data.trafficPaused, inspecting, testing, tab, interaction, hasCounters, hasPackets, hasLoss]);
  function graph() {
    if (data.trafficPaused) return tr("Traffic paused · Session totals preserved");
    if (!connected) return tr("Connect to see live statistics");
    if (tab === "Loss") {
      if (!udp) return lossUnavailableMessage(exitEngine);
      if (testing === "Loss") return tr("Testing UDP packet loss…");
      return loss.length ? <LossChart results={loss} /> : tr("Run a UDP loss test below");
    }
    if (tab === "Latency") {
      if (traceFailed) return tr("Latency unavailable · Retrying…");
      if (!latency.length || now - latency[latency.length - 1].at > 15000)
        return data.demo ? tr("Run an exit check below") : tr("Measuring exit latency…");
      return <NetworkChart metric="Latency" source={data.demo ? tr("Preview") : "Cloudflare"}
        samples={latency} now={now} />;
    }
    if (!available) return tr("Interface counters unavailable");
    if (tab === "Packets" && network.packetStats === false) return tr("Packet counters unavailable on this device");
    // A fresh connection has one or two samples: the chart would be a
    // flat line on the floor, so say samples are being collected
    // until there is a real series to draw.
    if (!current || points.length < 3) return t("usage.collecting");
    const packets = tab === "Packets";
    const samples = points
      .filter(p => current.at - p.at <= 60000 && p.seconds * 1000 <= MAX_SAMPLE_MS)
      .map(p => packets ? { at: p.at, value: p.perSecond }
        : { at: p.at, value: p.down, second: p.up });
    return <NetworkChart metric={packets ? "Packets" : "Usage"} source={scope}
      samples={samples} now={current.at} />;
  }
  const content = tab === "Bypass" ? null : graph();
  const disabled = !!data.trafficPaused || !connected || busy !== null || !!testing;
  const disabledReason = data.trafficPaused
    ? t("disabled.whilePaused")
    : !connected
      ? t("disabled.afterConnect")
      : busy !== null || testing
        ? t("disabled.whileBusy")
        : null;
  const bypass = data.mobile ? [
    ...data.settings.bypass_apps,
    ...(data.settings.bypass_mode === "only" ? [] : data.settings.bypass_services ?? []),
  ] : [...data.settings.bypass, ...(data.settings.bypass_processes ?? [])];
  const stats =
    range === "Session"
      ? total
      : range === "5 min"
        ? points.reduce(sum, empty)
        : period(history, range, new Date());
  const rangeLabels: Record<string, string> = {
    Today: tr("Today"), Week: tr("Week"), Month: tr("Month"),
    "All time": tr("All time"), "5 min": tr("5 min"), Session: tr("Session"),
  };
  return (
    <>
      <section className="network-panel" aria-label={tr("Network activity")}>
        <Tabs
          names={[{ value: "Usage", label: tr("Usage") }, { value: "Latency", label: tr("Latency") }, { value: "Loss", label: tr("Loss") }, { value: "Packets", label: tr("Packets") }, { value: "Bypass", label: tr("Bypass") }]}
          value={tab}
          select={name => { setTab(name); setInteraction(n => n + 1); setInspecting(false); }}
        />
        <div className="graph"
          onPointerDown={() => setInspecting(true)}
          onPointerUp={() => setInspecting(false)}
          onPointerCancel={() => setInspecting(false)}
          onPointerLeave={() => setInspecting(false)}
          onKeyDown={() => setInspecting(true)}
          onBlur={() => setInspecting(false)}>
          {tab === "Bypass" ? (
            <div className="bypass-tab">
              <strong>
                {data.mobile
                  ? data.settings.bypass_mode === "only"
                    ? tr("VPN-only apps")
                    : tr("Apps and services")
                  : tr("Bypass ranges and processes")}
              </strong>
              <span>
                {data.settings.bypass_enabled === false ? tr("Off · selections saved") : bypass.length
                  ? tr("{n} configured", { n: bypass.length })
                  : tr("None configured")}
              </span>
              <button className="manage" onClick={onBypass}>
                {tr("Manage bypass ({n}) ›", { n: bypass.length })}
              </button>
            </div>
          ) : typeof content === "string" ? (
            <div className="chart-message">
              <Icon name={data.trafficPaused ? "pause" : "activity"} size={22} />
              <span>{content}</span>
            </div>
          ) : content}
        </div>
      </section>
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
            <strong>{testing === "Loss" ? tr("Testing…") : tr("Test UDP loss")}</strong>
            <small>
              {disabled && disabledReason
                ? disabledReason
                : tr("10 DNS probes via the tunnel to 1.1.1.1")}
            </small>
          </div>
          <span>{lossPercent == null ? tr("Run") : tr("{n}% missed", { n: lossPercent })}</span>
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
                {link.primary ? tr("Primary · {name}", { name: link.name }) : tr("Secondary · {name}", { name: link.name })}
              </small>
            </div>
            <span>
              {network?.name === link.name && current
                ? size(current.down) + "/s"
                : link.metered
                  ? tr("Metered")
                  : link.validated === false
                    ? tr("Unverified")
                    : tr("Details")}
            </span>
            <Icon name="chevronRight" size={15} />
          </button>
          {expanded === link.name && (
            <div className="link-detail">
              {hasStats(link) ? (
                <>
                  <p>
                    {tr("Since interface start · ↓ {rx} · ↑ {tx} · {n} dropped", { rx: size(link.rx), tx: size(link.tx), n: link.dropped ?? 0 })}
                  </p>
                  <button
                    className="manage"
                    onClick={() =>
                      setMonitor(monitor === link.name ? "" : link.name)
                    }
                  >
                    {monitor === link.name
                      ? tr("Monitor default interface")
                      : tr("Monitor {name}", { name: link.name })}
                  </button>
                </>
              ) : (
                <p>
                  {tr("{metered} · {validation}. The chart counts VPN tunnel traffic across links.", {
                    metered: link.metered ? tr("Metered") : tr("Unmetered"),
                    validation: link.validated ? tr("Internet validated") : tr("Validation unavailable"),
                  })}
                </p>
              )}
            </div>
          )}
        </div>
      ))}
      <button className="line" onClick={onTest} disabled={disabled}
        aria-describedby={disabled && disabledReason ? "exit-test-reason" : undefined}>
        <i>
          <Icon name="globe" size={19} />
        </i>
        <div>
          <strong>{tr("Check exit latency")}</strong>
          <small id={disabled && disabledReason ? "exit-test-reason" : undefined}>
            {disabled && disabledReason
              ? disabledReason
              : connected && (exit || location)
                ? (exit?.ip ?? location?.ip)
                : route}
          </small>
        </div>
        <span>
          {busy === "test"
            ? tr("Testing…")
            : connected && !data.trafficPaused && (exit || location)
              ? (exit?.latency_ms ?? location?.latency_ms) + " ms"
              : "—"}
        </span>
      </button>
      <Streams session={session} data={data} />
      <button
        className="line"
        disabled={disabled}
        aria-describedby={disabled && disabledReason ? "speed-test-reason" : undefined}
        onClick={() => void run("Speed")}
      >
        <i>
          <Icon name="zap" size={18} />
        </i>
        <div>
          <strong>
            {testing === "Speed" ? tr("Testing download…") : tr("Test download speed")}
          </strong>
          <small id={disabled && disabledReason ? "speed-test-reason" : undefined}>
            {disabled && disabledReason
              ? disabledReason
              : tr("1 MB via the tunnel from Cloudflare")}
          </small>
        </div>
        <span>{speed ? speed.toFixed(2) + " Mbps" : "—"}</span>
      </button>
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
      <h2>{tr("Statistics")}</h2>
      <Tabs
        names={[{ value: "Today", label: tr("Today") }, { value: "Week", label: tr("Week") }, { value: "Month", label: tr("Month") }, { value: "All time", label: tr("All time") }]}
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
          <strong>{tr("Observed traffic · {range}", { range: rangeLabels[range] ?? range })}</strong>
          <small>
            {tr("{scope} · observed while connected", { scope: available ? scope : tr("Counters unavailable") })}
          </small>
        </div>
        <span>{size(stats.rx + stats.tx)}</span>
        <Icon name="chevronRight" size={15} />
      </button>
      {showTotals && (
        <div className="link-detail">
          <Tabs names={[{ value: "5 min", label: tr("5 min") }, { value: "Session", label: tr("Session") }]} value={range} select={setRange} />
          <p>
            {tr("↓ {rx} · ↑ {tx} · {n} packets", { rx: size(stats.rx), tx: size(stats.tx), n: stats.packets })}
          </p>
          <p>
            {network?.tunnel
              ? tr("Counts IP packets through the VPN, excluding bypassed traffic and tunnel overhead.")
              : tr("Includes all traffic on the monitored interface.")} {tr("History combines monitored sources and can include device totals from older versions.")}
          </p>
          <ConfirmAction label={tr("Clear history")} className="manage"
            message={tr("Clear daily traffic history?")} onConfirm={() => setHistory({})} />
        </div>
      )}
    </>
  );
}
