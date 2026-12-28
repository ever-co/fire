// SPDX-License-Identifier: Apache-2.0
// The recording-drift gate (spec F20, D-F20-49, D-F20-54, D-F20-57; E2E-5).
//
//   node drift/gate.ts [--jobs <n>] [--only <set>[,<set>…]] [--recorded <folder>] [--committed <folder>]
//
// The pages' replay tests are only as true as the recordings they replay. This records the nine
// sets that are flows again — from the build of this checkout, by the pages' own recorder, as each
// set's note says it was made (`record.ts`) — and holds each to the normal form of the committed
// set of its name (`normal.ts`, `compare.ts`, `judge.ts`). A field the server stopped sending, a
// status that changed, an event that no longer comes, a word of the contract said in a new place:
// each is a difference, printed with its set, its exchange and its pointer, and the gate fails.
//
// What to do then: if the server is right, record the set again (`apps/web/fixtures/README.md`)
// and commit it with the change that moved it; if it is not, the change broke the contract.
//
// `--recorded` compares a folder of sets recorded earlier, and records nothing. `--committed`
// names another folder than `apps/web/fixtures`. `--only` narrows the gate to the roots of the
// sets it names; an entry of `machine-dependent.json` is then not held to being used.
//
// This file is the command and nothing else: it runs whenever it is loaded, and nothing imports
// it. What it asks is in `judge.ts`.

import { rmSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { sentence } from './compare.ts';
import { FIXTURES, judge, machineDependent } from './judge.ts';
import { recordSets, SETS } from './record.ts';

const PACKAGE = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function argument(name: string): string | undefined {
  const index = process.argv.indexOf(`--${name}`);
  return index === -1 ? undefined : process.argv[index + 1];
}

const only = argument('only')?.split(',') ?? [];
const given = argument('recorded');
const committed = resolve(argument('committed') ?? FIXTURES);
const temporary = process.env['RUNNER_TEMP'];
const scratch = temporary === undefined || temporary === '' ? join(PACKAGE, '.state', 'drift-recorded') : join(temporary, 'fire-e2e-drift-recorded');
let recorded: string;
let sets: readonly string[];
if (given !== undefined) {
  recorded = resolve(given);
  sets = only.length === 0 ? SETS : only;
} else {
  recorded = scratch;
  rmSync(recorded, { recursive: true, force: true });
  sets = await recordSets(recorded, only, Number(argument('jobs') ?? '1'));
}
// A gate that compared nothing has held nothing: it never passes that way.
if (sets.length === 0) throw new Error('no set was recorded or named: the gate compared nothing');

const { differences, unused } = judge(sets, committed, recorded, machineDependent());
const lines = differences.map(sentence);
// The list is held to being needed only when every set was compared.
const idle = sets.length === SETS.length ? unused : [];
for (const entry of idle) {
  lines.push(`machine-dependent.json: the entry for ${entry.set} / ${entry.exchange} ${entry.pointer ?? ''} takes nothing out of any recording: remove it`);
}
if (given === undefined) rmSync(recorded, { recursive: true, force: true });
if (lines.length === 0) {
  process.stdout.write(`the recordings of ${sets.join(', ')} are what Fire answers now\n`);
} else {
  const named = [...new Set(differences.map((difference) => difference.set))];
  if (named.length > 0) {
    lines.push(
      '',
      `${String(differences.length)} differences in ${named.join(', ')}: what Fire answers these flows now is not what the committed recordings hold.`,
      'If Fire is right, record the set again (apps/web/fixtures/README.md) and commit it with the change; if it is not, the change broke the contract.'
    );
  }
  process.stdout.write(`${lines.join('\n')}\n`);
  // The exit code is set and the process left to end, so that a long report is written whole.
  process.exitCode = 1;
}
