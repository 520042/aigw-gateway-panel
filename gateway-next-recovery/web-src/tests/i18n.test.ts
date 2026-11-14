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
    expect(translate('zh', 'sourceCount', { count: 0 })).toBe('0 个上游');
    expect(translate('en', 'sourceCount', { count: 12 })).toBe('12 sources');
    expect(translate('en', 'deleteSourceConfirm', { name: '<script>$&' })).toContain('“<script>$&”');
  });
  it('localizes machine statuses and runtime limitations', () => {
    const t = (key: MessageKey) => translate('zh', key);
    expect(statusLabel('single_node', t)).toBe('单节点');
    expect(statusLabel('untested', t)).toBe('未测试');
    expect(statusLabel('request_history_latest_200', t)).toContain('200');
    expect(statusLabel('text_chat_only', t)).toContain('工具调用透传');
    expect(statusLabel('text_chat_only', t)).not.toContain('暂不支持工具');
    expect(statusLabel('plugins_descriptor_only', t)).toContain('暂不执行外部插件代码');
    expect(translate('en', 'textOnly')).toContain('tools are never executed');
    expect(describeErrorCode('ADMIN_AUTH_REQUIRED', 'en')).toContain('admin token');
  });
});
