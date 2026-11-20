// Global test setup.
//
// Two things every test file needed and most were setting up by hand.
import { configure } from '@testing-library/dom';

// The default 1000ms is tuned for isolated unit tests. These render whole pages
// and run alongside a Rust build, so a legitimately-slow query can cross it. A
// single test failing only under load is the worst kind of red: it is dismissed as
// "just flaky" and stops being read.
configure({ asyncUtilTimeout: 3_000 });

// jsdom does not implement these, and every page uses matchMedia for the layout
// breakpoint. Without a stub, `useNarrowLayout` would throw in the catch branch and
// silently take the desktop path in tests that do not set it up — hiding a
// narrow-layout regression rather than failing on it.
if (typeof window !== 'undefined' && !window.matchMedia) {
  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
    writable: true,
    value: (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }),
  });
}


// jsdom does not implement the HTML dialog element's modal methods, and every
// form in this app is a native <dialog>. Each test file used to polyfill these two
// itself; a file that forgot got a crash *inside the component* with a stack that
// pointed at Modal.tsx rather than at the missing stub, which reads like a product
// bug. Defining them once here removes that trap.
if (typeof HTMLDialogElement !== 'undefined') {
  if (!HTMLDialogElement.prototype.showModal) {
    HTMLDialogElement.prototype.showModal = function showModal() {
      this.setAttribute('open', '');
    };
  }
  if (!HTMLDialogElement.prototype.close) {
    HTMLDialogElement.prototype.close = function close() {
      this.removeAttribute('open');
    };
  }
}
