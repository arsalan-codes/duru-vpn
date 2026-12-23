export type Sample = {
  id: [number, number];
  ping: number | null;
  latency: number | null;
  score: number;
  time: number;
};
export type Feed = { cores?: string[]; names: string[]; skipped: number; remote: boolean };
export function serverRows(
  feeds: Feed[],
  results: Map<string, Sample>,
  query: string,
  sort: string,
  list = -1,
) {
  const needle = query.trim().toLowerCase();
  const rows = feeds
    .flatMap((f, i) =>
      f.names.map((name, j) => {
        const key = [i, j].join(",");
        const sample = results.get(key);
        const value =
          sample?.latency == null
            ? Infinity
            : sort === "ping"
              ? (sample.ping ?? Infinity)
              : sort === "latency"
                ? sample.latency
                : sample.score;
        return { i, j, key, name, core: f.cores?.[j], sample, value };
      }),
    )
    .filter((row) => (list < 0 || row.i === list) &&
      (row.name.toLowerCase().includes(needle) || row.core?.toLowerCase().includes(needle)));
  if (sort === "name") rows.sort((a, b) => a.name.localeCompare(b.name));
  else if (sort !== "original")
    rows.sort(
      (a, b) => a.value - b.value || Number(!!a.sample) - Number(!!b.sample),
    );
  return rows;
}
