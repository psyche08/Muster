// A running turn's clock and tokens beside its Working title (ADR 0411).
// Shared Rust decides the start time and the token label and leaves out what
// it does not know; only the clock is computed here, the same way as the
// Apple, Android and Windows shells.

/** "45s", "1m 12s", "2h 5m": whole seconds since the turn started. */
export function elapsedLabel(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${s % 60}s`;
  return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
}

/** "Working · 1m 12s · 3.4k tokens"; a zero start has no clock, an empty label no count. */
export function workingTitle(title: string, startedUnix: number, tokensLabel: string, nowSeconds: number): string {
  const clock = startedUnix > 0 ? elapsedLabel(nowSeconds - startedUnix) : '';
  return [title, clock, tokensLabel].filter((part: string): boolean => part !== '').join(' · ');
}
