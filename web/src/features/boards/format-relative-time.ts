const SECOND_MS = 1000;
const MINUTE_MS = 60 * SECOND_MS;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

export function formatRelativeTime(isoTimestamp: string, nowMs: number = Date.now()): string {
  const parsedMs = Date.parse(isoTimestamp);
  if (Number.isNaN(parsedMs)) {
    return isoTimestamp;
  }

  const diffMs = parsedMs - nowMs;
  const absMs = Math.abs(diffMs);
  const rtf = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

  if (absMs < MINUTE_MS) {
    return rtf.format(Math.round(diffMs / SECOND_MS), "second");
  }
  if (absMs < HOUR_MS) {
    return rtf.format(Math.round(diffMs / MINUTE_MS), "minute");
  }
  if (absMs < DAY_MS) {
    return rtf.format(Math.round(diffMs / HOUR_MS), "hour");
  }
  const days = Math.round(diffMs / DAY_MS);
  if (Math.abs(days) <= 30) {
    return rtf.format(days, "day");
  }
  return new Intl.DateTimeFormat("en", { month: "short", day: "numeric", year: "numeric" }).format(
    parsedMs,
  );
}
