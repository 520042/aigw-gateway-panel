// Layout probes, as source strings that a CDP client evaluates in the page.
//
// These live in one file because they were written four times in a row during
// reviews and each rewrite lost a lesson. The comments record which lesson, so the
// next person does not have to rediscover it (see UI-VERIFY.md for the full list).
//
// Usage from any CDP driver:
//   await send('Runtime.evaluate', { expression: PROBES.overflow, returnByValue: true })
//
// Every probe returns JSON of the shape { vw, vh, scope, findings: [...] } so a
// caller can log them uniformly.

/**
 * Elements that spill outside the viewport, ignoring anything inside a scroll
 * container.
 *
 * The scroll-container exception is not a detail: the history table and the
 * category strip are *meant* to scroll horizontally, and without the exception
 * every audit reports them as broken.
 */
export const overflow = `(() => {
  // clientWidth, not innerWidth: an element wider than the viewport widens
  // innerWidth to match it, so a probe using it measures against a viewport the
  // defect itself stretched. See UI-VERIFY.md section 5.
  const vw = document.documentElement.clientWidth, vh = window.innerHeight;
  const root = window.__auditRoot || document.querySelector('main') || document.body;
  const findings = [];
  for (const el of root.querySelectorAll('*')) {
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || cs.opacity === '0') continue;
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) continue;
    if (r.right <= vw + 1 && r.left >= -1) continue;
    let p = el.parentElement, scrollable = false;
    while (p && p !== root.parentElement) {
      const ox = getComputedStyle(p).overflowX;
      if (ox === 'auto' || ox === 'scroll') { scrollable = true; break; }
      p = p.parentElement;
    }
    if (scrollable) continue;
    findings.push({
      kind: 'overflow',
      tag: el.tagName.toLowerCase(),
      cls: (el.className || '').toString().slice(0, 30),
      left: Math.round(r.left), right: Math.round(r.right),
    });
  }
  return JSON.stringify({ vw, vh, findings });
})()`;

/**
 * Elements whose centre is covered by a different element.
 *
 * Rectangles intersecting is not the same as one hiding another: a sticky header
 * and the field beneath it have *overlapping* boxes only while scrolled, and a
 * field fully behind a bar has an *equal* box. Hit-testing the centre catches both
 * cases the rectangle comparison misses.
 */
export const covered = `(() => {
  const root = window.__auditRoot || document.querySelector('main') || document.body;
  const findings = [];
  const targets = root.querySelectorAll('input,select,textarea,button,a,[role="button"]');
  for (const el of targets) {
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || cs.opacity === '0') continue;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    // Off-screen elements are not covered, they are merely scrolled away.
    if (r.bottom < 0 || r.top > window.innerHeight) continue;
    const hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    if (!hit || hit === el || el.contains(hit) || hit.contains(el)) continue;
    findings.push({
      kind: 'covered',
      tag: el.tagName.toLowerCase(),
      cls: (el.className || '').toString().slice(0, 30),
      by: hit.tagName.toLowerCase() + '.' + (hit.className || '').toString().slice(0, 24),
    });
  }
  return JSON.stringify({ findings });
})()`;

/**
 * Sibling boxes that intersect inside one container.
 *
 * The cross-element probe cannot see this: two `span`s inside the same flex row can
 * overlap without either leaving its parent. Only direct children are compared,
 * because a parent always intersects its own descendants.
 */
export const siblingOverlap = `(() => {
  const root = window.__auditRoot || document.querySelector('main') || document.body;
  const findings = [];
  for (const el of root.querySelectorAll('*')) {
    if (el.tagName.toLowerCase() === 'svg') continue;
    const kids = [...el.children].filter(k => {
      const s = getComputedStyle(k);
      return s.display !== 'none' && s.visibility !== 'hidden' && k.getBoundingClientRect().height > 0;
    });
    if (kids.length < 2) continue;
    for (let i = 0; i < kids.length; i++) {
      for (let j = i + 1; j < kids.length; j++) {
        const a = kids[i].getBoundingClientRect(), b = kids[j].getBoundingClientRect();
        const ox = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const oy = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        // Ignore hairline touches from rounded corners and subpixel rounding.
        if (ox > 2 && oy > 2) {
          findings.push({
            kind: 'sibling-overlap',
            parent: (el.className || '').toString().slice(0, 24),
            a: (kids[i].textContent || '').trim().slice(0, 16),
            b: (kids[j].textContent || '').trim().slice(0, 16),
          });
        }
      }
    }
  }
  return JSON.stringify({ findings: findings.slice(0, 10), total: findings.length });
})()`;

/**
 * Is a panel actually on screen?
 *
 * The probe this file exists for: the login panel reported `present: true` for
 * weeks while sitting 3000px down the page. Nothing asked where it was.
 */
export const onScreen = selector => `(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  if (!el) return JSON.stringify({ present: false });
  const r = el.getBoundingClientRect();
  const cs = getComputedStyle(el);
  return JSON.stringify({
    present: true,
    top: Math.round(r.top), bottom: Math.round(r.bottom),
    left: Math.round(r.left), right: Math.round(r.right),
    width: Math.round(r.width), height: Math.round(r.height),
    onScreen: r.top >= -1 && r.bottom <= window.innerHeight + 1 && r.left >= -1 && r.right <= window.innerWidth + 1,
    position: cs.position,
    ariaModal: el.getAttribute('aria-modal'),
    bodyOverflow: document.body.style.overflow,
  });
})()`;

/**
 * Scroll a scrollable panel to the end and report what is clipped there.
 *
 * The bottom of a form is where a sticky footer hides the last field, and it is the
 * one place a top-of-form screenshot never shows.
 */
export const scrollEnd = selector => `(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  if (!el) return JSON.stringify({ present: false });
  el.scrollTop = el.scrollHeight;
  const er = el.getBoundingClientRect();
  const clipped = [];
  for (const f of el.querySelectorAll('input,select,textarea,button,label')) {
    const r = f.getBoundingClientRect();
    if (r.height < 1) continue;
    if (r.bottom > er.bottom + 2 || r.top < er.top - 2) {
      clipped.push({ tag: f.tagName.toLowerCase(), cls: (f.className || '').toString().slice(0, 22) });
    }
  }
  return JSON.stringify({ present: true, scrollTop: Math.round(el.scrollTop), scrollHeight: Math.round(el.scrollHeight), clientHeight: Math.round(el.clientHeight), clipped: clipped.slice(0, 8) });
})()`;

/**
 * Scope all probes to one element.
 *
 * Used whenever an overlay is open: the page behind a translucent backdrop yields
 * a dozen "overlaps" that are just dimmed text, and reporting them sends the next
 * person to fix a layout that is fine.
 */
export const scopeTo = selector => `(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  window.__auditRoot = el || null;
  return JSON.stringify({ scoped: el ? ${JSON.stringify(selector)} : null });
})()`;

/** Every probe that takes no argument, for a one-shot pass over the current page. */
export const all = { overflow, covered, siblingOverlap };
