import { describe, expect, it } from 'vitest';
import { en, zh, translate, statusLabel, type MessageKey } from '../src/i18n';
import { describeErrorCode } from '../src/i18n/errors';
describe('localization', () => {
  it('has complete Chinese/English coverage with matching interpolation slots', () => {
    expect(Object.keys(zh).sort()).toEqual(Object.keys(en).sort());
    for (const key of Object.keys(en) as MessageKey[]) {
      expect(zh[key].trim(), key).not.toBe(''); expect(en[key].trim(), key).not.toBe('');
      expect((zh[key].match(/\{\w+\}/g) ?? []).sort(), key).toEqual((en[key].match(/\{\w+\}/g) ?? []).sort());
    }
  });
  it('interpolates zero and special characters literally', () => {
    expect(translate('zh', 'providerModelsCount', { count: 0 })).toBe('0 个模型');
    expect(translate('en', 'providerModelsCount', { count: 12 })).toBe('12 models');
    expect(translate('en', 'providerDeleteConfirm', { name: '<script>$&' })).toContain('<script>$&');
  });
  it('localizes machine statuses and runtime limitations', () => {
    const t = (key: MessageKey) => translate('zh', key);
    expect(statusLabel('single_node', t)).toBe('单节点');
    expect(statusLabel('untested', t)).toBe('未测试');
    expect(statusLabel('request_history_latest_200', t)).toContain('200');
    expect(statusLabel('text_chat_only', t)).toContain('工具调用透传');
    expect(statusLabel('text_chat_only', t)).not.toContain('暂不支持工具');
    // The old descriptor-only claim was false once hooks ran in the isolated
    // host. A package page does run now, so that claim was split: only the agent
    // runtime is out of scope. The old code stays mapped for older servers.
    expect(statusLabel('plugin_page_and_agent_not_rendered', t)).toContain('page/agent');
    expect(statusLabel('plugin_agent_runtime_not_executed', t)).toContain('agent');
    expect(statusLabel('plugin_agent_runtime_not_executed', t)).not.toContain('page/agent');
    // The old claim ("not executed") is false now; the remaining fact is the
    // cost of running them in an isolated process, and the fallback rule.
    expect(translate('zh', 'pluginStrategyScope')).toContain('宿主常驻');
    expect(translate('en', 'pluginStrategyScope')).toContain('falls back to the listed order');
    expect(statusLabel('plugin_strategies_out_of_process', t)).toContain('20 ms');
    expect(translate('en', 'textOnly')).toContain('tools are never executed');
    // Images are transported now; claiming they are unsupported was a stale
    // statement the requirement (§4.11) contradicts.
    expect(translate('zh', 'textOnly')).toContain('图片只转发');
    expect(translate('en', 'textOnly')).toContain('never decoded or stored');
    expect(describeErrorCode('ADMIN_AUTH_REQUIRED', 'en')).toContain('admin token');
  });
});
