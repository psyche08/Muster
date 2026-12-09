// Display strings outside ArkUI attributes (ADR 0412). The shell's text lives
// in resources/base/element/string.json (English, the fallback) and
// resources/zh_CN/element/string.json (Simplified Chinese). Views hand
// `$r('app.string.…')` straight to components; code that needs a plain
// string (a menu item composed with a mark, a label in state, an error kept
// for display) resolves it here, in the language the resources resolve to.
import { common } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';

let host: common.Context | null = null;

/** The ability hands over its context before any view builds. */
export function attachStrings(context: common.Context): void {
  host = context;
}

/** The catalog text of `res`, with `%s` / `%d` (or `%1$s`) filled from `args`; '' before the ability starts. */
export function str(res: Resource, ...args: (string | number)[]): string {
  const context = host;
  if (context === null) return '';
  try {
    return context.resourceManager.getStringSync(res.id, ...args);
  } catch (e) {
    hilog.warn(0x4841, 'muster', 'string resource %{public}d unavailable: %{public}s', res.id, (e as Error).message);
    return '';
  }
}

/**
 * A ResourceStr as plain text, for attributes such as accessibilityText whose
 * string and Resource overloads are separate, so a union matches neither.
 */
export function plain(value: ResourceStr): string {
  return typeof value === 'string' ? value : str(value as Resource);
}
