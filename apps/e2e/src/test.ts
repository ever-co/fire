// SPDX-License-Identifier: Apache-2.0
// The suite's `test`: Playwright's, with the machine a worker starts (spec F20, D-F20-46).

import { test as base, type Page } from '@playwright/test';

import { startMachine, type Machine } from './machine.ts';

export { expect } from '@playwright/test';

export const test = base.extend<{ open: () => Promise<Page> }, { machine: Machine }>({
  // One machine for the worker: the journey's tests are steps on the same machine, in order.
  machine: [
    async ({}, use, worker) => {
      const machine = await startMachine(`${worker.project.name}-${String(worker.workerIndex)}`);
      try {
        await use(machine);
      } finally {
        await machine.stop();
      }
    },
    // The first start may compile the workspace; the bound is that of the build.
    { scope: 'worker', timeout: 60 * 60_000 }
  ],

  // Fire's own page, opened as `fire open` opens it: at a launch address that works once. The
  // address goes to the browser and nowhere else.
  open: async ({ page, machine }, use) => {
    await use(async () => {
      await page.goto(await machine.launch());
      return page;
    });
  }
});
