import { describe, expect, it } from 'vitest';
import { authKindFor, customDraft, nameFromEndpoint, providerDraft, providerIdFromEndpoint } from '../src/lib/connectionDraft';
import type { Provider } from '../src/lib/types';

describe('endpoint naming', () => {
  it('uses the host, dropping www and a default port', () => {
    expect(nameFromEndpoint('https://www.api.example.com/v1')).toBe('api.example.com');
    expect(nameFromEndpoint('https://api.example.com:443/v1')).toBe('api.example.com');
    expect(nameFromEndpoint('http://api.example.com:80')).toBe('api.example.com');
  });

  it('keeps a non-default port because it is part of where the endpoint lives', () => {
    expect(nameFromEndpoint('https://api.example.com:8443/v1')).toBe('api.example.com:8443');
  });

  it('falls back to the raw input instead of inventing a host', () => {
    expect(nameFromEndpoint('not a url')).toBe('not a url');
    expect(nameFromEndpoint('')).toBe('custom-endpoint');
  });
});

describe('provider id from an endpoint', () => {
  it('is a legal slug, never typed by the operator', () => {
    expect(providerIdFromEndpoint('https://api.example.com/v1')).toBe('api.example.com');
    expect(providerIdFromEndpoint('https://My_Host.example:9000/x')).toBe('my_host.example');
    expect(providerIdFromEndpoint('http://127.0.0.1:8080')).toBe('127.0.0.1');
  });

  it('still yields a legal id when the host starts with punctuation, and a fallback when empty', () => {
    expect(providerIdFromEndpoint('https://-odd.example')).toBe('odd.example');
    expect(providerIdFromEndpoint('')).toBe('custom-endpoint');
  });
});

describe('auth kind', () => {
  it('maps a driven flow to oauth/device and a key to api_key', () => {
    expect(authKindFor('device')).toBe('device');
    expect(authKindFor('manual')).toBe('api_key');
    expect(authKindFor('none')).toBe('none');
    expect(authKindFor('one_click')).toBe('oauth');
    expect(authKindFor('qr')).toBe('oauth');
    // A platform-specific password/PAT flow still ends in a stored account.
    expect(authKindFor('password')).toBe('oauth');
  });
});

const provider: Provider = {
  id: 'river', name: { default: 'River', translations: { 'zh-CN': '河流' } }, group: 'official',
  login: 'manual', base_url: 'https://river.example/v1', plugin_id: 'openai-compatible', models: [],
};

describe('platform draft', () => {
  it('takes address and implementation from the catalogue', () => {
    const draft = providerDraft(provider, 'zh', { id: 'key', kind: 'manual', available: true }, 'sk-x');
    expect(draft).toMatchObject({
      provider_id: 'river', display_name: '河流', implementation_kind: 'first_party',
      implementation_id: 'openai-compatible', base_url: 'https://river.example/v1',
      auth_kind: 'api_key', secret: 'sk-x', enabled: true,
    });
    expect(draft.capabilities).toEqual(['chat', 'models', 'stream']);
  });

  it('never carries a secret for a driven flow', () => {
    const draft = providerDraft(provider, 'en', { id: 'device', kind: 'device', available: true }, 'leftover');
    expect(draft.auth_kind).toBe('device');
    expect(draft.secret).toBeNull();
  });
});

describe('custom draft', () => {
  it('derives name, id and implementation from the endpoint and protocol', () => {
    const draft = customDraft('anthropic', 'https://api.example.com/v1/', 'sk-x');
    expect(draft.provider_id).toBe('api.example.com');
    expect(draft.display_name).toBe('api.example.com');
    expect(draft.base_url).toBe('https://api.example.com/v1');
    expect(draft.implementation_id).toBe('anthropic');
    expect(draft.capabilities).toEqual(['chat', 'models', 'stream', 'tools']);
    expect(draft.auth_kind).toBe('api_key');
  });
});
