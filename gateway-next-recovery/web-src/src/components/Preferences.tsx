import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { translate, type Translator } from '../i18n';
import { applyPreferences, readPreferences, savePreference, type Language, type Theme } from '../lib/preferences';

export interface PreferencesContextValue {
  language: Language; theme: Theme; t: Translator;
  setLanguage: (language: Language) => void; setTheme: (theme: Theme) => void;
}
const PreferencesContext = createContext<PreferencesContextValue | null>(null);
export function PreferencesProvider({ children }: { children: ReactNode }) {
  const [prefs, setPrefs] = useState(readPreferences);
  useEffect(() => { applyPreferences(prefs); }, [prefs]);
  const setLanguage = (language: Language) => {
    savePreference('language', language);
    setPrefs(previous => ({ ...previous, language }));
  };
  const setTheme = (theme: Theme) => {
    savePreference('theme', theme);
    setPrefs(previous => ({ ...previous, theme }));
  };
  return <PreferencesContext.Provider value={{ ...prefs, setLanguage, setTheme, t: (key, params) => translate(prefs.language, key, params) }}>{children}</PreferencesContext.Provider>;
}
export function usePreferences(): PreferencesContextValue {
  const context = useContext(PreferencesContext);
  if (!context) throw new Error('PreferencesProvider missing');
  return context;
}
