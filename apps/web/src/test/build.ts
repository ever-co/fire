// SPDX-License-Identifier: Apache-2.0
// The production build, made from a test (spec F13). Vitest runs with `NODE_ENV=test`, under which
// the build is not the one `pnpm --filter ever-fire-web build` makes; this builds as that command
// does, so what a test reads is what is shipped and what `fire` embeds.

import { build } from 'vite';

export async function productionBuild(root: string, outDir: string): Promise<void> {
  const before = process.env['NODE_ENV'];
  process.env['NODE_ENV'] = 'production';
  try {
    await build({ root, mode: 'production', logLevel: 'silent', build: { outDir, emptyOutDir: true } });
  } finally {
    if (before === undefined) delete process.env['NODE_ENV'];
    else process.env['NODE_ENV'] = before;
  }
}
