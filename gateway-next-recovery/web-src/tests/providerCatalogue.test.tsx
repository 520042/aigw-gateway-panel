// Provider catalogue helpers: grouping, login methods and counts.
//
// G6 removed the source form that consumed `providerPreset`; these helpers are
// still live in the Discover/Plugins/Providers surfaces, so their normalization
// rules stay pinned here.
import { describe, expect, it } from 'vitest';
import {
  GROUP_HINT, GROUP_LABEL, GROUP_OPEN_BY_DEFAULT, PROVIDER_GROUPS,
  groupOf, loginIsDriven, providerCounts, providerMethods,
} from '../src/lib/providers';
import type { Provider } from '../src/lib/types';

const provider = (overrides: Partial<Provider> = {}): Provider => ({
  id: 'p1',
  name: { default: 'Platform' },
  group: 'official',
  login: 'manual',
  base_url: 'https://api.example/v1',
  login_url: null,
  plugin_id: 'openai-compatible',
  login_params: null,
  models: ['m'],
  note: null,
  ...overrides,
});

const catalogue: Provider[] = [
  provider({ id: 'official-one', group: 'official', login: 'manual' }),
  provider({ id: 'client-one', group: 'client', login: 'device', login_params: { token_endpoint: 'https://a.example/token' } }),
  provider({ id: 'sub-one', group: 'sub', login: 'oauth', login_params: { authorize_endpoint: 'https://a.example/a', token_endpoint: 'https://a.example/t' } }),
  provider({ id: 'free-one', group: 'free', login: 'none' }),
  provider({ id: 'charity-one', group: 'charity', login: 'manual' }),
];

describe('provider catalogue helpers', () => {
  it('maps every known group and treats an unknown one as custom', () => {
    for (const group of PROVIDER_GROUPS) {
      expect(groupOf(provider({ group }))).toBe(group);
    }
    const unknown = provider({ group: 'brand-new' as Provider['group'] });
    expect(groupOf(unknown)).toBe('custom');
  });

  it('separates a flow the gateway drives from one it cannot', () => {
    expect(loginIsDriven('device')).toBe(true);
    expect(loginIsDriven('oauth')).toBe(true);
    expect(loginIsDriven('qr')).toBe(true);
    expect(loginIsDriven('one_click')).toBe(true);
    expect(loginIsDriven('manual')).toBe(false);
    expect(loginIsDriven('none')).toBe(false);
  });

  it('counts totals from the catalogue, not from a constant', () => {
    const counts = providerCounts(catalogue, new Set(['client-one']));
    expect(counts.total).toBe(5);
    expect(counts.linked).toBe(1);
    // `sub-one` has both endpoints; `client-one` has a token endpoint. Only the
    // flows the host can actually start count as driven.
    expect(counts.driven).toBe(2);
  });

  it('normalizes a legacy provider to one method and hides an unimplemented one', () => {
    const legacy = provider({ id: 'legacy-manual', login: 'manual' });
    expect(providerMethods(legacy)).toEqual([
      { id: 'manual', kind: 'manual', label: null, params: null, available: true },
    ]);
    const driven = provider({
      id: 'legacy-device', login: 'device',
      login_params: { token_endpoint: 'https://a.example/token' },
    });
    expect(providerMethods(driven)[0].available).toBe(true);
    const unimplemented = provider({ id: 'legacy-one-click', login: 'one_click' });
    expect(providerMethods(unimplemented)[0].available).toBe(false);
  });

  it('has a label, hint and fold state for every group', () => {
    expect(Object.keys(GROUP_OPEN_BY_DEFAULT).sort()).toEqual([...PROVIDER_GROUPS].sort());
    expect(Object.keys(GROUP_LABEL).sort()).toEqual([...PROVIDER_GROUPS].sort());
    expect(Object.keys(GROUP_HINT).sort()).toEqual([...PROVIDER_GROUPS].sort());
  });
});