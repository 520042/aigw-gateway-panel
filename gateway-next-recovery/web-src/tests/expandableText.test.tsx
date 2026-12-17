// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { PreferencesProvider } from '../src/components/Preferences';
import { ExpandableText } from '../src/components/ExpandableText';

let scrollHeight = 90;

beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, 'scrollHeight', {
    configurable: true, get: () => scrollHeight,
  });
  Object.defineProperty(HTMLElement.prototype, 'clientHeight', {
    configurable: true, get: () => 54,
  });
});

afterEach(() => {
  delete (HTMLElement.prototype as { scrollHeight?: number }).scrollHeight;
  delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
  cleanup();
});

describe('a clamped description', () => {
  it('offers expand only when the text really overflows, and can collapse again', async () => {
    render(<PreferencesProvider><ExpandableText text="a long description" /></PreferencesProvider>);
    const button = await screen.findByRole('button', { name: '展开介绍' });
    const paragraph = screen.getByText('a long description');
    expect(paragraph.className).toContain('clamped');
    fireEvent.click(button);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    expect(paragraph.className).toContain('expanded');
    fireEvent.click(button);
    expect(paragraph.className).toContain('clamped');
  });

  it('shows no control when the text fits in the reserved lines', () => {
    scrollHeight = 54;
    render(<PreferencesProvider><ExpandableText text="short" /></PreferencesProvider>);
    expect(screen.queryByRole('button')).toBeNull();
  });
});
