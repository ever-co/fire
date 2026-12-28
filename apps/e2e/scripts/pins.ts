// SPDX-License-Identifier: Apache-2.0
// The browser the installed Playwright names, against the pipeline's pins (spec F20, D-F20-45).
//
//   node scripts/pins.ts
//
// Prints the version and the revision of the headless shell of Chromium that the installed
// Playwright looks for, and the folder it looks in. Where CHROMIUM_VERSION and CHROMIUM_REVISION
// are set — the workflow sets them beside the digest of the archive — it also holds them to those
// of the package, and exits 1 when they differ: the package, the two values and the digest move
// together, in one commit.

import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const NAME = 'chromium-headless-shell';

interface Browser {
  name: string;
  revision: string;
  browserVersion?: string;
}

// `@playwright/test` brings `playwright`, which brings `playwright-core`, whose file names the browsers.
const from = (base: string, name: string): string => createRequire(base).resolve(`${name}/package.json`);
const core = dirname(from(from(from(import.meta.url, '@playwright/test'), 'playwright'), 'playwright-core'));
const listed = (JSON.parse(readFileSync(join(core, 'browsers.json'), 'utf8')) as { browsers: Browser[] }).browsers;
const browser = listed.find((one) => one.name === NAME);
if (browser === undefined) throw new Error(`the installed Playwright names no ${NAME}`);

const version = browser.browserVersion ?? '';
process.stdout.write(`${NAME} ${version}, revision ${browser.revision}\n`);
process.stdout.write(`folder ${NAME.replaceAll('-', '_')}-${browser.revision}\n`);

const pinned = { version: process.env['CHROMIUM_VERSION'], revision: process.env['CHROMIUM_REVISION'] };
if (pinned.version !== undefined || pinned.revision !== undefined) {
  if (pinned.version !== version || pinned.revision !== browser.revision) {
    process.stderr.write(
      `the workflow pins ${NAME} ${pinned.version ?? '(no version)'}, revision ${pinned.revision ?? '(no revision)'}, and the installed ` +
        `Playwright looks for ${version}, revision ${browser.revision}: CHROMIUM_VERSION, CHROMIUM_REVISION and CHROMIUM_SHA256 ` +
        'in .github/workflows/ci.yml move with the version of @playwright/test in apps/e2e/package.json, in one commit\n'
    );
    process.exit(1);
  }
  process.stdout.write('the workflow pins the same\n');
}
