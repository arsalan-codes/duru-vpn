import { parseLogLine } from "../format";

export function LogLines({
  lines,
  empty,
  compact = false,
}: {
  lines: string[];
  empty?: string;
  compact?: boolean;
}) {
  if (lines.length === 0) {
    return <div className="log-empty">{empty}</div>;
  }

  return (
    <div className={`log-lines${compact ? " is-compact" : ""}`}>
      {lines.map((line, index) => {
        const parts = parseLogLine(line);
        const ui = line.includes("duru-vpn-ui:");
        const level = parts.level?.toLowerCase();
        return (
          <div
            className="log-line"
            data-level={level ?? (ui ? "ui" : "plain")}
            key={`${index}-${line.slice(0, 32)}`}
          >
            {parts.time && <span className="log-time">{parts.time}</span>}
            {parts.level && <span className="log-level">{parts.level}</span>}
            <span className="log-msg">{parts.message}</span>
          </div>
        );
      })}
    </div>
  );
}
