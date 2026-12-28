// SPDX-License-Identifier: Apache-2.0
// The browser suite (spec F20, §9.4): Fire's own page, in a real browser, at two widths.
//
// One journey per width, each on a machine of its own (`src/machine.ts`), its tests in order on
// that machine. Nothing is retried: a test that passes on its second try is a failure the first
// try showed (D-F20-48). Every limit below is the bound of a wait for something — an element, an
// answer, a state — and never a length of time waited out.

import { defineConfig } from '@playwright/test';

/** The two widths of the exit demos (F13 D-F13-54, F14 D-F14-24). */
const WIDE = { width: 1470, height: 695 };
const NARROW = { width: 320, height: 695 };

export default defineConfig({
  testDir: 'tests',
  outputDir: 'test-results',
  fullyParallel: false,
  // One worker for each width; the sources' test shares one of them.
  workers: 2,
  retries: 0,
  forbidOnly: process.env['CI'] !== undefined,
  // A whole part of the journey — a setup carried to DONE on a shared runner — fits well inside.
  timeout: 20 * 60_000,
  expect: { timeout: 2 * 60_000 },
  reporter: [['list', { printSteps: true }]],
  use: {
    headless: true,
    locale: 'en-GB',
    timezoneId: 'UTC',
    actionTimeout: 2 * 60_000,
    navigationTimeout: 2 * 60_000,
    // What a failed test leaves under `test-results`: its trace, a screenshot, the page's snapshot.
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    // "Copy the command" writes to the clipboard, and the journey reads what it wrote.
    permissions: ['clipboard-read', 'clipboard-write']
  },
  projects: [
    { name: 'sources', testMatch: /sources\.spec\.ts$/ },
    { name: 'wide-1470', testMatch: /journey\.spec\.ts$/, use: { viewport: WIDE } },
    { name: 'narrow-320', testMatch: /journey\.spec\.ts$/, use: { viewport: NARROW } }
  ]
});
