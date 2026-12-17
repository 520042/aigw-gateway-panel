import { describe, expect, it, vi, afterEach } from 'vitest';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { readPreferences, savePreference, applyPreferences, preferenceKeys, type Preferences, type StorageLike } from '../src/lib/preferences';
function store(values: Record<string, string> = {}): StorageLike {
  return { getItem: key => values[key] ?? null, setItem: (key, value) => { values[key] = value; }, removeItem: key => { delete values[key]; } };
}
afterEach(() => vi.unstubAllGlobals());
describe('preferences', () => {
  it('defaults to Chinese/dark and rejects invalid stored values', () => {
    expect(readPreferences(store())).toEqual({ language: 'zh', theme: 'dark' });
    expect(readPreferences(store({ [preferenceKeys.theme]: 'system', [preferenceKeys.language]: '<script>' }))).toEqual({ language: 'zh', theme: 'dark' });
  });
  it('loads theme/language independently and updates only one value', () => {
    const storage = store(); savePreference('theme', 'dark', storage); savePreference('language', 'en', storage);
    expect(readPreferences(storage)).toEqual({ language: 'en', theme: 'dark' });
    savePreference('theme', 'light', storage);
    expect(readPreferences(storage)).toEqual({ language: 'en', theme: 'light' });
  });
  it('survives blocked storage getters and setters', () => {
    const blocked = { getItem() { throw new Error('blocked'); }, setItem() { throw new Error('blocked'); }, removeItem() { throw new Error('blocked'); } };
    expect(readPreferences(blocked)).toEqual({ language: 'zh', theme: 'dark' });
    expect(() => savePreference('theme', 'light', blocked)).not.toThrow();
    vi.stubGlobal('window', Object.defineProperty({}, 'localStorage', { get() { throw new Error('blocked'); } }));
    expect(readPreferences()).toEqual({ language: 'zh', theme: 'dark' });
  });
  it('applies attributes without replacing mounted DOM or form state', () => {
    const documentElement = { dataset: {}, style: {}, lang: '' };
    vi.stubGlobal('document', { documentElement });
    applyPreferences({ language: 'en', theme: 'dark' });
    expect(documentElement).toEqual({ dataset: { theme: 'dark' }, style: { colorScheme: 'dark' }, lang: 'en' });
  });
});

const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8');
const bootScript = html.match(/<script>([\s\S]*?)<\/script>/)?.[1];
const bootCases: {
  name: string;
  values?: Record<string, string>;
  blocked?: 'methods' | 'getter' | 'theme';
  expected: Preferences;
}[] = [
  { name: 'empty storage', expected: { language: 'zh', theme: 'dark' } },
  { name: 'invalid storage', values: { [preferenceKeys.theme]: 'system', [preferenceKeys.language]: '<script>' }, expected: { language: 'zh', theme: 'dark' } },
  { name: 'blocked storage reads', blocked: 'methods', expected: { language: 'zh', theme: 'dark' } },
  { name: 'blocked localStorage getter', blocked: 'getter', expected: { language: 'zh', theme: 'dark' } },
  { name: 'saved light', values: { [preferenceKeys.theme]: 'light', [preferenceKeys.language]: 'en' }, expected: { language: 'en', theme: 'light' } },
  { name: 'saved dark', values: { [preferenceKeys.theme]: 'dark', [preferenceKeys.language]: 'en' }, expected: { language: 'en', theme: 'dark' } },
  { name: 'saved Chinese', values: { [preferenceKeys.theme]: 'light', [preferenceKeys.language]: 'zh' }, expected: { language: 'zh', theme: 'light' } },
  { name: 'invalid theme with saved English', values: { [preferenceKeys.theme]: 'invalid', [preferenceKeys.language]: 'en' }, expected: { language: 'en', theme: 'dark' } },
  { name: 'saved light with invalid language', values: { [preferenceKeys.theme]: 'light', [preferenceKeys.language]: 'invalid' }, expected: { language: 'zh', theme: 'light' } },
  { name: 'blocked theme read with saved English', blocked: 'theme', values: { [preferenceKeys.language]: 'en' }, expected: { language: 'en', theme: 'dark' } },
];

describe('real HTML early boot', () => {
  it('defaults to dark before scripts and runs boot before fallback styles', () => {
    expect(html).toContain('<html lang="zh-CN" data-theme="dark">');
    expect(html).toContain('<title>gateway·next — 控制台 / Console</title>');
    expect(html).toContain('html{background:#0c0b12;color:#efedf7;color-scheme:dark}');
    expect(html).toContain('html[data-theme=light]{background:#f6f3fb;color:#2b243c;color-scheme:light}');
    expect(bootScript).toBeTruthy();
    expect(html.indexOf('<script>')).toBeLessThan(html.indexOf('<style>'));
  });

  it.each(bootCases)('matches runtime and does not reset preferences for $name', ({ values = {}, blocked, expected }) => {
    const savedValues = { ...values };
    const storage = store(savedValues);
    const setItem = vi.spyOn(storage, 'setItem');
    const removeItem = vi.spyOn(storage, 'removeItem');
    if (blocked === 'methods' || blocked === 'theme') {
      vi.spyOn(storage, 'getItem').mockImplementation(key => {
        if (blocked === 'methods' || key === preferenceKeys.theme) throw new Error('blocked');
        return savedValues[key] ?? null;
      });
    }
    const earlyDocument = { documentElement: { dataset: {}, style: {}, lang: '' } };
    const environment = Object.defineProperty({ document: earlyDocument }, 'localStorage', {
      get() {
        if (blocked === 'getter') throw new Error('blocked');
        return storage;
      },
    });

    expect(bootScript).toBeTruthy();
    runInNewContext(bootScript!, environment);
    expect(earlyDocument.documentElement).toEqual({
      dataset: { theme: expected.theme },
      lang: expected.language === 'zh' ? 'zh-CN' : 'en',
      style: { colorScheme: expected.theme },
    });

    const runtimeDocument = { documentElement: { dataset: {}, style: {}, lang: '' } };
    vi.stubGlobal('window', environment);
    vi.stubGlobal('document', runtimeDocument);
    const preferences = readPreferences();
    expect(preferences).toEqual(expected);
    applyPreferences(preferences);
    expect(runtimeDocument.documentElement).toEqual(earlyDocument.documentElement);
    expect(setItem).not.toHaveBeenCalled();
    expect(removeItem).not.toHaveBeenCalled();
    expect(savedValues).toEqual(values);
  });
});
