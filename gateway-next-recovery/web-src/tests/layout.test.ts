import { describe, expect, it } from 'vitest';
import { readFileSync } from 'node:fs';

const css = readFileSync(new URL('../src/styles/layout.css', import.meta.url), 'utf8');

// Source-level guard for the missing desktop shell rule. Browser geometry
// checks additionally verify the rendered layout at desktop/mobile widths.
describe('responsive shell stylesheet', () => {
  it('anchors absolute screen-reader headings inside the table scroll container', () => {
    const features = readFileSync(new URL('../src/styles/features.css', import.meta.url), 'utf8');
    const scroll = features.match(/\.table-scroll\s*\{([^}]+)\}/)?.[1] ?? '';
    expect(scroll).toMatch(/position:\s*relative\s*;/);
    expect(scroll).toMatch(/overflow-x:\s*auto\s*;/);
  });
  it('keeps entity cards equal height so one row shared by two cards is aligned', () => {
    const features = readFileSync(new URL('../src/styles/features.css', import.meta.url), 'utf8');
    const grid = features.match(/\.entity-grid\s*\{([^}]+)\}/)?.[1] ?? '';
    const card = features.match(/\.entity-card\s*\{([^}]+)\}/)?.[1] ?? '';
    const content = features.match(/\.entity-content\s*\{([^}]+)\}/)?.[1] ?? '';
    expect(grid).toMatch(/align-items:\s*stretch\s*;/);
    expect(card).toMatch(/height:\s*100%\s*;/);
    expect(content).toMatch(/height:\s*100%\s*;/);
    expect(features).toMatch(/\.entity-foot\s*\{\s*margin-top:\s*auto\s*;/);
  });

  it('defines the desktop grid before responsive overrides', () => {
    const desktop = css.split('@media')[0];
    const shell = desktop.match(/\.app-shell\s*\{([^}]+)\}/)?.[1] ?? '';
    expect(shell).toMatch(/display:\s*grid\s*;/);
    expect(shell).toMatch(/grid-template-columns:\s*208px\s+minmax\(0,\s*1fr\)\s*;/);
    expect(shell).toMatch(/align-items:\s*start\s*;/);
    expect(shell).toMatch(/min-height:\s*100dvh\s*;/);
  });

  it('keeps the narrow-screen single-column override', () => {
    expect(css).toMatch(/@media\s*\(max-width:\s*760px\)\s*\{\s*\.app-shell\s*\{\s*grid-template-columns:\s*minmax\(0,\s*1fr\)/);
    expect(css).toMatch(/\.sidebar\s*\{\s*position:\s*static;\s*height:\s*auto;/);
  });
});

const base = readFileSync(new URL('../src/styles/base.css', import.meta.url), 'utf8');
const features = readFileSync(new URL('../src/styles/features.css', import.meta.url), 'utf8');

// 480px is the phone breakpoint: the sidebar becomes a three-column icon grid,
// the dialog is capped by the viewport rather than a fixed 480px, and a context
// menu opened near the right edge may not run off the screen. jsdom computes no
// layout, so these are source assertions; the rendered geometry is checked by
// scripts/ui-audit.mjs at 480/390/1440 against a real instance.
describe('480px phone breakpoint', () => {
  const narrow = css.match(/@media \(max-width: 480px\) \{([\s\S]*?)\n\}/)?.[1] ?? '';

  it('turns the sidebar into a three-column icon grid', () => {
    expect(narrow).toMatch(/\.sidebar nav \{[^}]*grid-template-columns:\s*repeat\(3,/);
    expect(narrow).toMatch(/\.nav-item \{[^}]*flex-direction:\s*column;/);
  });

  it('caps the dialog by the viewport instead of a fixed width', () => {
    expect(base).toMatch(/\.modal \{[^}]*width:\s*min\(480px,\s*calc\(100vw - 32px\)\)/);
    expect(base).toMatch(/\.modal-wide \{[^}]*width:\s*min\(720px,\s*calc\(100vw - 32px\)\)/);
    expect(base).toMatch(/@media \(max-width: 480px\) \{ \.modal-body \{ padding: 16px; \}/);
  });

  it('keeps a context menu inside the viewport on a phone', () => {
    const menu = features.match(/\.context-menu \{([^}]+)\}/)?.[1] ?? '';
    expect(menu).toMatch(/max-width:\s*min\(280px,\s*calc\(100vw - 16px\)\)/);
  });
});
