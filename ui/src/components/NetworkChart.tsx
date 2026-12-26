import { useId, useState, type PointerEvent } from "react";
import { lossSummary, MAX_SAMPLE_MS, seriesStats, size, smoothPath, timeWindow, type PlotPoint } from "../traffic";
import { tr } from "../i18n";
import "./network-chart.css";

type Metric = "Usage" | "Packets" | "Latency";

function format(value: number, metric: Metric) {
  switch (metric) {
    case "Usage": return size(value) + "/s";
    case "Latency": return Math.round(value) + " ms";
    case "Packets": return value.toLocaleString("en-US", { maximumFractionDigits: 1 }) + " pkt/s";
  }
}

export function NetworkChart({ samples, metric, source, now }: {
  samples: PlotPoint[];
  metric: Metric;
  source: string;
  now: number;
}) {
  const gradient = useId();
  const [picked, setPicked] = useState<number | null>(null);
  const maxGap = metric === "Latency" ? 15000 : MAX_SAMPLE_MS;
  const { points, duration, ceiling, segments } = timeWindow(samples, now, maxGap);
  const last = points.length - 1;
  const index = points.findIndex(p => p.at === picked);
  const selected = points[index < 0 ? last : index];
  if (!selected) return <div className="chart-message">{tr("Waiting for a new sample…")}</div>;

  const age = Math.max(0, Math.round((now - selected.at) / 1000));
  const when = age > 0 ? tr("{n}s ago", { n: age }) : tr("Now");
  const name = metric === "Usage" ? tr("Download") : metric === "Packets" ? tr("Packets") : tr("HTTPS latency");
  const y = (v: number) => 100 - 100 * v / ceiling;
  const secondary = metric === "Usage";
  const legend = [
    { label: name, value: selected.value },
    ...(secondary ? [{ label: tr("Upload"), value: selected.second ?? 0 }] : []),
  ];
  const description = legend.map(l => l.label + " " + format(l.value, metric)).join(", ");
  const stats = seriesStats(points.map(p => p.value));
  const peakPoint = points[stats.peakIndex];

  function inspect(event: PointerEvent<HTMLDivElement>) {
    const rect = event.currentTarget.getBoundingClientRect();
    const x = (event.clientX - rect.left) / rect.width;
    const nearest = points.reduce((a, b) => Math.abs(a.x - x) < Math.abs(b.x - x) ? a : b);
    setPicked(nearest.at);
  }

  return (
    <div className="net-chart">
      <div className="net-readout">
        {legend.map(({ label, value }, i) => (
          <div className={i ? "net-secondary" : "net-primary"} key={label}>
            <span>{secondary ? (i ? "↑ " : "↓ ") : ""}{label}</span>
            <strong>{format(value, metric)}</strong>
          </div>
        ))}
        <div className="net-source">
          <span>{source}</span>
          <strong>{when}</strong>
        </div>
      </div>
      <div className="net-plot">
        <div className="net-scale" aria-hidden="true">
          <span>{format(ceiling, metric)}</span>
          <span>{format(ceiling / 2, metric)}</span>
          <span>0</span>
        </div>
        <div
          className="net-trace"
          role="slider"
          aria-label={metric === "Usage" ? tr("Usage history") : metric === "Packets" ? tr("Packets history") : tr("Latency history")}
          aria-valuemin={0}
          aria-valuemax={last}
          aria-valuenow={index < 0 ? last : index}
          aria-valuetext={when + ", " + description}
          tabIndex={0}
          onPointerDown={event => {
            event.currentTarget.setPointerCapture(event.pointerId);
            inspect(event);
          }}
          onPointerMove={event => {
            if (event.pointerType === "mouse" || event.buttons) inspect(event);
          }}
          onPointerLeave={() => setPicked(null)}
          onPointerUp={event => { if (event.pointerType !== "mouse") setPicked(null); }}
          onPointerCancel={() => setPicked(null)}
          onBlur={() => setPicked(null)}
          onKeyDown={event => {
            const current = index < 0 ? last : index;
            switch (event.key) {
              case "ArrowLeft": case "ArrowDown": setPicked(points[Math.max(0, current - 1)].at); break;
              case "ArrowRight": case "ArrowUp": setPicked(current >= last - 1 ? null : points[current + 1].at); break;
              case "Home": setPicked(points[0].at); break;
              case "End": case "Escape": setPicked(null); break;
              default: return;
            }
            event.preventDefault();
          }}
        >
          <svg viewBox="0 0 600 100" preserveAspectRatio="none" aria-hidden="true">
            {[0, 50, 100].map(level => (
              <path className="net-grid" d={`M0 ${level} H600`} key={level} />
            ))}
            {stats.average > 0 && (
              <path className="net-average" d={`M0 ${y(stats.average)} H600`} />
            )}
            {legend.map(({ label }, series) => {
              const fill = gradient + series;
              return (
                <g key={label} className={series ? "net-secondary" : "net-primary"}>
                  <defs>
                    <linearGradient id={fill} x1="0" x2="0" y1="0" y2="1">
                      <stop offset="0" stopColor="currentColor" stopOpacity=".38" />
                      <stop offset="1" stopColor="currentColor" stopOpacity=".015" />
                    </linearGradient>
                  </defs>
                  {segments.map((segment, i) => {
                    const path = smoothPath(segment.map(point => {
                      const value = series ? point.second ?? 0 : point.value;
                      return { x: point.x * 600, y: y(value) };
                    }));
                    const left = segment[0].x * 600;
                    const right = segment[segment.length - 1].x * 600;
                    return segment.length === 1
                      ? <path key={i} className="net-line" d={path + " h0.1"} />
                      : <g key={i}>
                          <path d={path + ` L${right},100 L${left},100 Z`} fill={`url(#${fill})`} />
                          <path d={path} className="net-line" />
                        </g>;
                  })}
                </g>
              );
            })}
          </svg>
          {index >= 0 && <span className="net-guide" style={{ left: selected.x * 100 + "%" }} />}
          {legend.map(({ label, value }, i) => (
            <span key={label} className={"net-marker " + (i ? "net-secondary" : "net-primary")}
              style={{ left: selected.x * 100 + "%", top: y(value) + "%" }} />
          ))}
          {peakPoint && stats.peak > 0 && (
            <span className="net-peak" style={{ left: peakPoint.x * 100 + "%", top: y(stats.peak) + "%" }}>
              {format(stats.peak, metric)}
            </span>
          )}
          <div className="net-axis" aria-hidden="true">
            {[1, 2/3, 1/3, 0].map(f => <span key={f}>{f ? tr("{n}s", { n: Math.round(duration * f / 1000) }) : tr("Now")}</span>)}
          </div>
        </div>
      </div>
      <div className="net-stats">
        <span>{tr("Peak")} <strong>{format(stats.peak, metric)}</strong></span>
        <span>{tr("Average")} <strong>{format(stats.average, metric)}</strong></span>
        <span className="net-window">{tr("Last {n}s", { n: Math.round(duration / 1000) })}</span>
      </div>
    </div>
  );
}

export function LossChart({ results }: { results: boolean[] }) {
  const { missed, percent } = lossSummary(results);
  return (
    <div className="loss-chart">
      <div className="net-readout">
        <div><span>{tr("UDP loss")}</span><strong>{percent}%</strong></div>
        <div><span>{tr("Received")}</span><strong>{results.length - missed} / {results.length}</strong></div>
        <div className="net-source"><span>{tr("DNS probes")}</span><strong>1.1.1.1</strong></div>
      </div>
      <div className="probe-row" role="list" aria-label={tr("UDP probe results")}>
        {results.map((ok, i) => (
          <span key={i} role="listitem" data-ok={ok}
            aria-label={ok ? tr("Probe {n} received", { n: i + 1 }) : tr("Probe {n} missed", { n: i + 1 })}>
            <b>{ok ? "✓" : "×"}</b>{i + 1}
          </span>
        ))}
      </div>
    </div>
  );
}
