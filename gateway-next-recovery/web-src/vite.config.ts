// `vitest/config` re-exports Vite's defineConfig with the `test` key typed.
// Importing from 'vite' types the config as UserConfigExport, which rejects
// `test` and fails typecheck.
import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  base: '/app/',
  build: { outDir: '../web-dist', emptyOutDir: true },
  test: {
    // Testing Library's `findBy*` / `waitFor` give up after 1000ms by default.
    // That is generous for a unit test and too tight here: these tests render the
    // real page tree, and the suite runs while the Rust workspace is compiling, so
    // a query occasionally lands past the default. The symptom was one test
    // failing inside `verify` and passing when run alone — a flake nobody can
    // reproduce, which is worse than a slow suite.
    //
    // Raised in the setup file rather than per-test, so every test gets the same
    // budget instead of only the ones that have flaked so far.
    setupFiles: ['./tests/setup.ts'],
    // A hung query still fails: this bounds the whole test, not the query.
    testTimeout: 10_000,
    // Serialise the files. The suite has one recurring flake — a page test that
    // times out only when the whole suite runs, never alone — and the cause is
    // shared state: jsdom globals, the fake fetch installed per file, and a bound
    // document listener in the drawer. Running files one at a time removes the
    // class of failure instead of raising a timeout until it stops happening, at
    // the cost of about a second of wall clock.
    fileParallelism: false,
  },
});
