// @vitest-environment jsdom
//
// The adjustment editor. The backend supported delete/set/rename for a while with
// no way to reach it from the console, so what these cover is the part that was
// missing: building a rule, and refusing to build one that cannot work.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { PreferencesProvider } from '../src/components/Preferences';
import { AdjustmentEditor } from '../src/pages/sources/AdjustmentEditor';
import type { AdjustmentRule } from '../src/lib/types';

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

function mount(rules: AdjustmentRule[] = [], onChange = vi.fn()) {
  render(<PreferencesProvider><AdjustmentEditor rules={rules} onChange={onChange} /></PreferencesProvider>);
  return onChange;
}

describe('adjustment editor', () => {
  it('builds a delete rule from a field name alone', () => {
    const onChange = mount();
    fireEvent.change(screen.getByTestId('adjustment-field'), { target: { value: 'tools' } });
    fireEvent.click(screen.getByTestId('adjustment-add'));
    expect(onChange).toHaveBeenCalledWith([{ field: 'tools', mode: 'delete' }]);
  });

  it('refuses a set rule without a value and a rename without a target', () => {
    // Storing either would produce a rule the backend rejects on every request,
    // which reads as a source that fails for no visible reason.
    const onChange = mount();
    fireEvent.change(screen.getByTestId('adjustment-field'), { target: { value: 'temperature' } });
    fireEvent.change(screen.getByTestId('adjustment-mode'), { target: { value: 'set' } });
    fireEvent.click(screen.getByTestId('adjustment-add'));
    expect(onChange).not.toHaveBeenCalled();

    fireEvent.change(screen.getByTestId('adjustment-mode'), { target: { value: 'rename' } });
    fireEvent.click(screen.getByTestId('adjustment-add'));
    expect(onChange).not.toHaveBeenCalled();
  });

  it('keeps a JSON value as JSON rather than stringifying it', () => {
    const onChange = mount();
    fireEvent.change(screen.getByTestId('adjustment-field'), { target: { value: 'max_tokens' } });
    fireEvent.change(screen.getByTestId('adjustment-mode'), { target: { value: 'set' } });
    fireEvent.change(screen.getByTestId('adjustment-value'), { target: { value: '4096' } });
    fireEvent.click(screen.getByTestId('adjustment-add'));
    expect(onChange).toHaveBeenCalledWith([{ field: 'max_tokens', mode: 'set', value: 4096 }]);
  });

  it('renders existing rules and removes by position', () => {
    const onChange = mount([
      { field: 'tools', mode: 'delete' },
      { field: 'messages', mode: 'rename', to: 'input' },
    ]);
    const list = screen.getByTestId('adjustment-list');
    expect(list.textContent).toContain('delete tools');
    expect(list.textContent).toContain('rename messages');
    const remove = list.querySelectorAll('button')[0];
    fireEvent.click(remove);
    expect(onChange).toHaveBeenCalledWith([{ field: 'messages', mode: 'rename', to: 'input' }]);
  });

  it('shows no list when there are no rules', () => {
    mount([]);
    expect(screen.queryByTestId('adjustment-list')).toBeNull();
  });
});
