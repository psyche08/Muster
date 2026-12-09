// A running turn's tokens and clock beside its Working title (ADR 0411).
// Shared Rust decides the start time and the token label and leaves out what
// it does not know; only the clock is computed here, the same way as the
// Apple, Android and Windows shells.

/** "0:45", "1:12", "1:02:03": a stopwatch of whole seconds since the turn started. */
export function elapsedLabel(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = `${s % 60}`.padStart(2, '0');
  return h > 0 ? `${h}:${`${m}`.padStart(2, '0')}:${sec}` : `${m}:${sec}`;
}

/** "Working · 3.4k tokens · 1:12"; a zero start has no clock, an empty label no count. */
export function workingTitle(title: string, startedUnix: number, tokensLabel: string, nowSeconds: number): string {
  const clock = startedUnix > 0 ? elapsedLabel(nowSeconds - startedUnix) : '';
  return [title, tokensLabel, clock].filter((part: string): boolean => part !== '').join(' · ');
}
