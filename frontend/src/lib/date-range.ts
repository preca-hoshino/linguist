/** Calendar dates are stored as local YYYY-MM-DD values in the URL. */
export function parseLocalDate(value: string): Date | undefined {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
  if (!match) return undefined;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const result = new Date(0);
  result.setFullYear(year, month - 1, day);
  result.setHours(0, 0, 0, 0);
  return year >= 100 &&
    result.getFullYear() === year &&
    result.getMonth() === month - 1 &&
    result.getDate() === day
    ? result
    : undefined;
}

export function formatLocalDate(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

/** Return inclusive start and exclusive day-after-end in UTC; each local day respects DST. */
export function dateRangeBounds(from: string, to: string): { startTime?: string; endTime?: string } {
  const start = parseLocalDate(from);
  const end = parseLocalDate(to);
  if (end) end.setDate(end.getDate() + 1);
  return { startTime: start?.toISOString(), endTime: end?.toISOString() };
}

export function isWithinDateRange(
  iso: string,
  bounds: { startTime?: string; endTime?: string },
): boolean {
  const time = Date.parse(iso);
  if (!Number.isFinite(time)) return false;
  return (
    (!bounds.startTime || time >= Date.parse(bounds.startTime)) &&
    (!bounds.endTime || time < Date.parse(bounds.endTime))
  );
}

/** Returns true when a custom end date is empty or includes today (live data still arrives). */
export function isDateRangeLive(to: string): boolean {
  if (!to) return true;
  const today = formatLocalDate(new Date());
  return to >= today;
}
