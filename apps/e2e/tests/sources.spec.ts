// SPDX-License-Identifier: Apache-2.0
// The suite's own rules, read from its sources (spec F20, D-F20-45, D-F20-48; A-F20-29).

import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { expect, test } from '@playwright/test';

import config from '../playwright.config.ts';

const PACKAGE = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/** Every source file of the suite: what it runs, what it starts, what it compares. */
function sources(): string[] {
  const found: string[] = [];
  const walk = (folder: string): void => {
    for (const entry of readdirSync(folder, { withFileTypes: true })) {
      const path = join(folder, entry.name);
      if (entry.isDirectory()) walk(path);
      else if (/\.(ts|tsx|mts|js|mjs)$/.test(entry.name)) found.push(path);
    }
  };
  for (const folder of ['src', 'tests', 'scripts', 'drift', 'nightly']) {
    try {
      walk(join(PACKAGE, folder));
    } catch (error) {
      // A folder that is not there yet holds no source.
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
    }
  }
  found.push(join(PACKAGE, 'playwright.config.ts'));
  return found;
}

test('no source of the suite waits for a length of time', () => {
  // Each is written in two halves here, so that this file does not hold what it looks for.
  const fixedWaits = [
    ['waitFor', 'Timeout'],
    ['set', 'Timeout'],
    ['set', 'Interval'],
    ['sle', 'ep('],
    ['timers/', 'promises'],
    ['Atomics.', 'wait']
  ].map((halves) => halves.join(''));
  // The one use that is a bound and not a wait: the runner's own limit of a test, set on `test`.
  const bound = ['test.', 'set', 'Timeout('].join('');
  const held: string[] = [];
  for (const file of sources()) {
    const text = readFileSync(file, 'utf8').replaceAll(bound, '');
    for (const word of fixedWaits) if (text.includes(word)) held.push(`${file.slice(PACKAGE.length + 1)}: ${word}`);
  }
  expect(held, 'a test waits for an event — an element, an answer, a line, an exit — and a limit is only its bound').toEqual([]);
});

test('nothing is retried', () => {
  expect(config.retries).toBe(0);
  for (const project of config.projects ?? []) expect(project.retries ?? 0, project.name).toBe(0);
});

test('the runner and the scanner are named by exact versions', () => {
  const manifest = JSON.parse(readFileSync(join(PACKAGE, 'package.json'), 'utf8')) as { dependencies?: object; devDependencies: Record<string, string> };
  // Development dependencies only: nothing of the suite is shipped or compiled into a page.
  expect(manifest.dependencies ?? {}).toEqual({});
  for (const name of ['@playwright/test', '@axe-core/playwright']) {
    expect(manifest.devDependencies[name], name).toMatch(/^\d+\.\d+\.\d+$/);
  }
});
