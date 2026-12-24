import { nextGraph, rotationMs } from "../privacy";
import { ConfirmAction } from "./ui";
import type { ExitLocation } from "../countries";
import { LossChart, NetworkChart } from "./NetworkChart";
import { useEffect, useRef, useState } from "react";
import type { Busy, ExitCheck, UiState } from "../types";
import { Icon } from "../icons";
import { backend } from "../bridge";
import { lossUnavailableMessage } from "../platform";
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
  const scope = network?.tunnel ? "VPN tunnel" : network?.name ?? "Interface";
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
    if (data.trafficPaused) return "Traffic paused · Session totals preserved";
    if (!connected) return "Connect to see live statistics";
    if (tab === "Loss") {
      if (!udp) return lossUnavailableMessage(exitEngine);
      if (testing === "Loss") return "Testing UDP packet loss…";
      return loss.length ? <LossChart results={loss} /> : "Run a UDP loss test below";
    }
    if (tab === "Latency") {
      if (traceFailed) return "Latency unavailable · Retrying…";
      if (!latency.length || now - latency[latency.length - 1].at > 15000)
        return data.demo ? "Run an exit check below" : "Measuring exit latency…";
      return <NetworkChart metric="Latency" source={data.demo ? "Preview" : "Cloudflare"}
        samples={latency} now={now} />;
    }
    if (!available) return "Interface counters unavailable";
    if (tab === "Packets" && network.packetStats === false) return "Packet counters unavailable on this device";
    if (!current) return "Collecting traffic samples…";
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
  return (
    <>
      <section className="network-panel" aria-label="Network activity">
        <Tabs
          names={["Usage", "Latency", "Loss", "Packets", "Bypass"]}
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
                    ? "VPN-only apps"
                    : "Apps and services"
                  : "Bypass ranges and processes"}
              </strong>
              <span>
                {data.settings.bypass_enabled === false ? "Off · selections saved" : bypass.length
                  ? `${bypass.length} configured`
                  : "None configured"}
              </span>
              <button className="manage" onClick={onBypass}>
                {"Manage bypass"} (
                {bypass.length}) ›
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
            <strong>{testing === "Loss" ? "Testing…" : "Test UDP loss"}</strong>
            <small>10 DNS probes via the tunnel to 1.1.1.1</small>
          </div>
          <span>{lossPercent == null ? "Run" : lossPercent + "% missed"}</span>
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
                  . The chart counts VPN tunnel traffic across links.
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
            : connected && !data.trafficPaused && (exit || location)
              ? (exit?.latency_ms ?? location?.latency_ms) + " ms"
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
          <strong>Observed traffic · {range}</strong>
          <small>
            {available ? scope : "Counters unavailable"} · observed while connected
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
            {network?.tunnel
              ? "Counts IP packets through the VPN, excluding bypassed traffic and tunnel overhead."
              : "Includes all traffic on the monitored interface."} History combines monitored sources and can include device totals from older versions.
          </p>
          <ConfirmAction label="Clear history" className="manage"
            message="Clear daily traffic history?" onConfirm={() => setHistory({})} />
        </div>
      )}
    </>
  );
}
