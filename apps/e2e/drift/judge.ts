// SPDX-License-Identifier: Apache-2.0
// The recording-drift gate's judgement (spec F20, D-F20-49): each set recorded now, held to the
// committed set of its name, with the list of what depends on the machine that recorded.
//
// `gate.ts` is the command that records and then asks this; the gate's own tests ask it of copies.

import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { compare, Removals, type Difference, type MachineDependent } from './compare.ts';
import { contractWords, normalSet } from './normal.ts';

const HERE = dirname(fileURLToPath(import.meta.url));
/** The committed sets. */
export const FIXTURES = resolve(HERE, '..', '..', 'web', 'fixtures');

/** What the gate found: the differences, and the entries of the list that took nothing out. */
export interface Judgement {
  differences: Difference[];
  unused: MachineDependent[];
}

/** The members an entry of the list may have. */
const MEMBERS: readonly string[] = ['set', 'exchange', 'pointer', 'itself', 'requirement', 'reason'];

/** The list of what depends on the machine that recorded. */
export function machineDependent(file = join(HERE, 'machine-dependent.json')): MachineDependent[] {
  const entries = JSON.parse(readFileSync(file, 'utf8')) as MachineDependent[];
  for (const entry of entries) {
    const said = (member: 'set' | 'exchange' | 'reason'): boolean => typeof entry[member] === 'string' && entry[member] !== '';
    // An entry names a pointer — the empty one is the whole body — or says the exchange itself is the machine's.
    const names = entry.itself === true ? entry.pointer === undefined : typeof entry.pointer === 'string';
    if (!said('set') || !said('exchange') || !said('reason') || !names) {
      throw new Error(`machine-dependent.json: an entry needs a set, an exchange, a reason, and a pointer or "itself": ${JSON.stringify(entry)}`);
    }
    // A member the gate does not read would be a promise it does not keep.
    const unread = Object.keys(entry).filter((member) => !MEMBERS.includes(member));
    if (unread.length > 0) throw new Error(`machine-dependent.json: the gate reads no ${unread.join(', ')}: ${JSON.stringify(entry)}`);
  }
  return entries;
}

/** Holds each named set recorded in `recorded` to the committed set of its name in `committed`. */
export function judge(sets: readonly string[], committed: string, recorded: string, entries: readonly MachineDependent[]): Judgement {
  const words = contractWords();
  const removals = new Removals(entries);
  const differences: Difference[] = [];
  for (const set of sets) {
    if (!existsSync(join(committed, set, 'recording.json'))) {
      differences.push({ set, exchange: 'recording.json', says: 'the committed set is not there' });
      continue;
    }
    differences.push(...compare(normalSet(join(committed, set), words), normalSet(join(recorded, set), words), removals));
  }
  return { differences, unused: removals.unused() };
}
