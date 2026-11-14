export type Language = 'zh' | 'en';
export type Theme = 'light' | 'dark';
export interface Preferences { language: Language; theme: Theme }
export interface StorageLike { getItem(key: string): string | null; setItem(key: string, value: string): void; removeItem(key: string): void }
export const preferenceKeys = { theme: 'gateway.console.theme', language: 'gateway.console.language' } as const;

export function localStore(): StorageLike | undefined {
  try { return window.localStorage; } catch { return undefined; }
}
export function readPreferences(store: StorageLike | undefined = localStore()): Preferences {
  let theme: Theme = 'dark';
  let language: Language = 'zh';
  try {
    const savedTheme = store?.getItem(preferenceKeys.theme);
    if (savedTheme === 'light' || savedTheme === 'dark') theme = savedTheme;
  } catch { /* Storage may be disabled. */ }
  try { if (store?.getItem(preferenceKeys.language) === 'en') language = 'en'; } catch { /* Use the default independently. */ }
  return { theme, language };
}
export function savePreference(key: keyof Preferences, value: string, store = localStore()): void {
  try { store?.setItem(preferenceKeys[key], value); } catch { /* The current session still updates. */ }
}
export function applyPreferences(prefs: Preferences): void {
  document.documentElement.dataset.theme = prefs.theme;
  document.documentElement.lang = prefs.language === 'zh' ? 'zh-CN' : 'en';
  document.documentElement.style.colorScheme = prefs.theme;
}
