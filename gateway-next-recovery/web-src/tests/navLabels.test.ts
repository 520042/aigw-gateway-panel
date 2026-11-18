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

  it('the accounts page heading is the nav label, not a second name for it', () => {
    // The page now renders `t('subscriptions')`; a separate `accountsPageTitle`
    // existed and said the same thing twice.
    expect(zh.subscriptions).toBe('凭据与授权');
    expect(en.subscriptions).toBe('Credentials');
    expect('accountsPageTitle' in zh).toBe(false);
    expect('accountsPageTitle' in en).toBe(false);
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
