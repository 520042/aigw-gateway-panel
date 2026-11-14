import { Moon, Sun } from 'lucide-react';
import type { Language } from '../lib/preferences';
import { usePreferences } from './Preferences';
export function PreferenceControls({ modal = false }: { modal?: boolean }) {
  const { t, language, theme, setLanguage, setTheme } = usePreferences();
  return <div className="preference-controls"><label className="language-select"><span className="sr-only">{t('language')}</span>
    <select data-testid={modal ? 'modal-language-select' : 'language-select'} value={language} onChange={event => setLanguage(event.target.value as Language)}><option value="zh">简体中文</option><option value="en">English</option></select>
    </label><button type="button" className="icon-button" data-testid={modal ? 'modal-theme-toggle' : 'theme-toggle'} title={`${t('theme')}: ${t(theme === 'light' ? 'dark' : 'light')}`} aria-label={`${t('theme')}: ${t(theme === 'light' ? 'dark' : 'light')}`} onClick={() => setTheme(theme === 'light' ? 'dark' : 'light')}>{theme === 'light' ? <Moon size={17} /> : <Sun size={17} />}</button>
  </div>;
}
