// SPDX-License-Identifier: Apache-2.0
// The command that records the nine sets that are flows (spec F20, D-F20-49; `record.ts`).
//
//   node drift/record-sets.ts --out <folder> [--only <set>[,<set>…]] [--jobs <n>]
//
// With `--out ../web/fixtures` the committed sets themselves are recorded again; their notes are
// kept, to be brought up to date. This file is the command and nothing else: it runs whenever it
// is loaded, and nothing imports it.

import { resolve } from 'node:path';

import { recordSets } from './record.ts';

function argument(name: string): string | undefined {
  const index = process.argv.indexOf(`--${name}`);
  return index === -1 ? undefined : process.argv[index + 1];
}

const out = argument('out');
if (out === undefined) throw new Error('--out <folder> is needed: the sets are written to <folder>/<set>/');
const recorded = await recordSets(resolve(out), argument('only')?.split(',') ?? [], Number(argument('jobs') ?? '1'));
process.stdout.write(`recorded ${recorded.join(', ')} into ${resolve(out)}\n`);
