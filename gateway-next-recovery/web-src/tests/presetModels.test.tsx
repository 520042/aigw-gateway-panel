// @vitest-environment jsdom
//
// Adding a source from the catalogue must carry over what the catalogue already
// knows. The model list did not: `useState(source?.models ?? '')` ignored the
// preset, so every source added from the catalogue opened with an empty model box
// and a "no models yet" verification panel — for a platform whose nine models were
// already recorded. Found by clicking through the flow, not by any test.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { PreferencesProvider } from '../src/components/Preferences';
import { SourceForm, type SourcePreset } from '../src/pages/sources/SourceForm';
import { api } from '../src/lib/api';

const provider = {
  id: 'anon-ovh', name: { default: 'OVHcloud' }, group: 'free' as const, login: 'none' as const,
  base_url: 'https://oai.example/v1', login_url: null, plugin_id: 'openai-compatible',
  login_params: null, models: ['m-one', 'm-two', 'm-three'], note: null,
};

const presetFor = (p: typeof provider): SourcePreset => ({
  id: p.id, name: p.name.default, base_url: p.base_url, plugin_id: p.plugin_id,
  models: p.models, login: p.login,
});

function mount(preset?: SourcePreset) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <PreferencesProvider><SourceForm preset={preset} onClose={() => {}} onSaved={() => {}} /></PreferencesProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} } });
  vi.spyOn(api, 'plugins').mockResolvedValue({
    plugins: [{
      id: 'openai-compatible', version: '1', api_version: 1, name: 'OpenAI compatible',
      description: null, adapter_kind: 'openai_compatible', chat: true, embeddings: false,
      streaming: true, tool_calling: true, vision: false, built_in: true, manifest: null,
    }], skipped: [],
  });
  vi.spyOn(api, 'providers').mockResolvedValue({ providers: [provider], skipped: [] });
  vi.spyOn(api, 'verification').mockResolvedValue({
    settings: { enabled: false, models: [] }, revision: 1, checks: [], batches: [],
    automatic_attempts_today: 0, daily_limit: 20,
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('a source added from the catalogue', () => {
  it('carries the platforms model list into the form', async () => {
    mount(presetFor(provider));
    const models = await screen.findByTestId('source-models') as HTMLTextAreaElement;
    // The catalogue recorded three models; the form must start with them rather
    // than an empty box the operator has to retype.
    expect(models.value).toBe('m-one\nm-two\nm-three');
  });

  it('lists those models as verification candidates instead of claiming none exist', async () => {
    mount(presetFor(provider));
    await screen.findByTestId('source-models');
    // "暂无模型" beside a filled model box is the confusing state this prevents.
    expect(screen.queryByText('暂无模型，请手动添加模型 ID 或同步。')).toBeNull();
    for (const model of provider.models) {
      expect(screen.getByRole('checkbox', { name: model })).toBeTruthy();
    }
  });

  it('still lets a hand-typed source start from an empty model list', async () => {
    mount();
    const models = await screen.findByTestId('source-models') as HTMLTextAreaElement;
    expect(models.value).toBe('');
  });
});
