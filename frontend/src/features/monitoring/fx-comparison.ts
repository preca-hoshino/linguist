export interface FxComparisonPoint {
  date: string;
  rate: string | null;
}

export interface FxComparisonSeries {
  key: string;
  points: FxComparisonPoint[];
}

/** Normalize each pair against the selected start date, never a later observation. */
export function normalizeFxComparison(start: string, series: FxComparisonSeries[]) {
  const byDate = new Map<string, Record<string, number>>();
  const unavailable: string[] = [];
  for (const item of series) {
    const baseline = item.points.find((point) => point.date === start)?.rate;
    const initial = baseline === null || baseline === undefined ? NaN : Number(baseline);
    if (!Number.isFinite(initial) || initial <= 0) {
      unavailable.push(item.key);
      continue;
    }
    for (const point of item.points) {
      if (!byDate.has(point.date)) byDate.set(point.date, {});
      const value = point.rate === null ? NaN : Number(point.rate);
      if (Number.isFinite(value) && value > 0) {
        const values = byDate.get(point.date);
        if (values) values[item.key] = value / initial * 100;
      }
    }
  }
  return {
    points: [...byDate].sort(([a], [b]) => a.localeCompare(b)).map(([label, values]) => ({ label, values })),
    unavailable,
  };
}
