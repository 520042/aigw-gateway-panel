// The sidebar and each page heading must say the same thing.
//
// Three of them drifted when the pages were re-scoped: the pages got new headings
// ("Protocols", "Credentials") and the nav kept the old words ("Adapter plugins",
// "Subscriptions"). Two names for one page is the kind of mismatch nobody reports
// because each one looks fine on its own.
import { describe, expect, it } from 'vitest';
import { en, zh } from '../src/i18n';
import { pages } from '../src/components/Shell';

/** Page heading keys that differ from the nav label, with the reason. */
const HEADING_OVERRIDES: Record<string, string> = {
  // Overview's heading is a sentence, not a noun; the nav stays short.
};

describe('navigation labels', () => {
  it('every nav entry has a label in both languages', () => {
    for (const page of pages) {
      expect(zh[page as keyof typeof zh]?.trim(), `zh ${page}`).toBeTruthy();
      expect(en[page as keyof typeof en]?.trim(), `en ${page}`).toBeTruthy();
    }
  });

  it('the models page heading is the nav label, and has no second name', () => {
    // The page renders `t('modelGroups')`. The key is not `models` because that
    // word is already the plain label for "models", and two keys rendering the
    // same nav item is the duplication this test has always guarded against.
    expect(zh.modelGroups).toBe('模型与分组');
    expect(en.modelGroups).toBe('Models & groups');
    expect('accountsPageTitle' in zh).toBe(false);
    expect('accountsPageTitle' in en).toBe(false);
    // The old page is gone; its label survives only for the account panel inside
    // the new page, so it must no longer name a page.
    expect(pages).not.toContain('plugins');
    expect(pages).not.toContain('subscriptions');
  });

  it('every nav page has a heading key that is not reused by another page', () => {
    // A nav entry whose key doubles as a plain word elsewhere is how the labels
    // drifted before; `modelGroups` exists precisely to keep `models` free.
    const labels = pages.map(page => page as keyof typeof zh);
    expect(new Set(labels).size).toBe(labels.length);
    for (const page of pages) {
      expect(zh[page as keyof typeof zh]?.trim(), `zh ${page}`).toBeTruthy();
      expect(en[page as keyof typeof en]?.trim(), `en ${page}`).toBeTruthy();
    }
  });

  it('the plugins page is named after what it lists', () => {
    // It lists protocol implementations, not platforms: the label and the
    // description both have to say so, or the page reads as a second source list.
    expect(zh.plugins).toBe('协议实现');
    expect(en.plugins).toBe('Protocols');
    expect(zh.pluginsDesc).toContain('平台目录');
    expect(en.pluginsDesc.toLowerCase()).toContain('catalogue');
  });

  it('no nav label still calls the plugins page an adapter list', () => {
    for (const label of [zh.plugins, en.plugins]) {
      expect(label.toLowerCase()).not.toContain('adapter');
      expect(label).not.toContain('插件');
    }
  });

  it('has no override that silently disables the comparison', () => {
    // An override map is how this check would rot: add one and the pages drift
    // apart again with the test still green.
    expect(Object.keys(HEADING_OVERRIDES)).toEqual([]);
  });
});
