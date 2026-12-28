// SPDX-License-Identifier: Apache-2.0
// Runs Playwright's command line with the browser kept in this package (spec F20, D-F20-45).
//
//   node scripts/playwright.ts install chromium-headless-shell
//   node scripts/playwright.ts test [what Playwright's `test` takes]
//
// Playwright looks for its browsers in a folder of the person's profile unless it is told another.
// It is told this package's `.browsers`, always: the suite puts nothing in a profile, and the
// pipeline unpacks the archive it verified into the same folder.

import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const cli = join(dirname(createRequire(import.meta.url).resolve('@playwright/test/package.json')), 'cli.js');
const ran = spawnSync(process.execPath, [cli, ...process.argv.slice(2)], {
  cwd: root,
  env: { ...process.env, PLAYWRIGHT_BROWSERS_PATH: join(root, '.browsers') },
  stdio: 'inherit'
});
if (ran.error !== undefined) throw ran.error;
process.exit(ran.status ?? 1);
