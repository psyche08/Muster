// The display language (ADR 0412): the system language, or the per-app
// choice Settings › General › Language writes as the app's preferred
// language, which the OS resolves resources by. The Rust core is told the
// language the catalog resolved (`core_locale`), never the system's, so
// native and Rust text agree.
import { i18n } from '@kit.LocalizationKit';
import { common } from '@kit.AbilityKit';
import { preferences } from '@kit.ArkData';
import { hilog } from '@kit.PerformanceAnalysisKit';

/** Follow the system. */
export const LANGUAGE_SYSTEM = '';
/** What Settings offers, in its order: System, English, Simplified Chinese. */
export const LANGUAGE_TAGS: string[] = [LANGUAGE_SYSTEM, 'en', 'zh-Hans'];

function family(tag: string): string {
  return tag.split('-')[0].toLowerCase();
}

/**
 * The row Settings shows. `getAppPreferredLanguage` reports the system
 * language when nothing is set, so "System" and an explicit language equal to
 * the system's look alike there; the stored choice tells them apart while the
 * app's preferred language still agrees with it.
 */
export function languageChoice(stored: string, appPreferred: string): string {
  if (stored === LANGUAGE_SYSTEM || LANGUAGE_TAGS.indexOf(stored) < 0) return LANGUAGE_SYSTEM;
  return family(stored) === family(appPreferred) ? stored : LANGUAGE_SYSTEM;
}

@ObservedV2
export class LanguagePrefs {
  @Trace choice: string = LANGUAGE_SYSTEM;
  private store: preferences.Preferences | null = null;

  open(context: common.UIAbilityContext): void {
    let stored = LANGUAGE_SYSTEM;
    try {
      this.store = preferences.getPreferencesSync(context, { name: 'muster-display' });
      stored = String(this.store.getSync('appLanguage', LANGUAGE_SYSTEM));
    } catch (_) {}
    let preferred = '';
    try {
      preferred = i18n.System.getAppPreferredLanguage();
    } catch (_) {}
    this.choice = languageChoice(stored, preferred);
  }

  /**
   * Sets the app's preferred language: a language switches the resources at
   * once, System ('default') at the next start. False when the OS refused.
   */
  choose(tag: string): boolean {
    try {
      i18n.System.setAppPreferredLanguage(tag === LANGUAGE_SYSTEM ? 'default' : tag);
    } catch (e) {
      hilog.warn(0x4841, 'muster', 'app language not set: %{public}s', (e as Error).message);
      return false;
    }
    this.choice = tag;
    try {
      this.store?.putSync('appLanguage', tag);
      this.store?.flush().catch((): void => {});
    } catch (_) {}
    return true;
  }
}

export const languagePrefs: LanguagePrefs = new LanguagePrefs();
