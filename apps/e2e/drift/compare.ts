// SPDX-License-Identifier: Apache-2.0
// Two normal forms of one set, compared (spec F20, D-F20-49).
//
// The committed set and the set recorded now must have the same normal form. What depends on the
// machine that recorded — the quick look at the real hardware, an operating system's name, a
// command for its shell — is named once, in `machine-dependent.json`: an entry takes its pointer,
// and everything below it, out of both sides before they are compared; an entry for an exchange
// itself takes out an exchange the flow makes only where the machine has the hardware for it. An
// entry that takes nothing out of either side is itself a failure: the list holds only what is
// needed.
//
// Whether the benchmark's requirement held is the load of the runner that recorded, and so is what
// follows from it (D-F20-57). An entry marked `requirement` takes its place out only where the two
// recordings measured different outcomes; where they measured the same one, it is compared.
//
// A difference names the set, the exchange and the pointer, so that the person who reads it knows
// which recording to look at.

import type { Found, NormalSet, Outline } from './normal.ts';

/** One place where the committed set and the set recorded now differ. */
export interface Difference {
  set: string;
  /** An exchange's name, or `stream` for the recorded events. */
  exchange: string;
  /** The pointer in the body, where the difference is in one. */
  pointer?: string;
  says: string;
}

/** One entry of `machine-dependent.json`. */
export interface MachineDependent {
  /** A set's name, or `*` for every set. */
  set: string;
  /** An exchange's name, `*` standing for any run of characters in it; `stream:<event>` for the events of that name. */
  exchange: string;
  /** The pointer taken out, with everything below it; the empty pointer is the whole body. Not given with `itself`. */
  pointer?: string;
  /**
   * The exchange itself is the machine's: the flow asks it once for each device the machine has. With `requirement`,
   * the exchange is answered one way in each outcome — its status and its body — and is taken out whole.
   */
  itself?: boolean;
  /**
   * What is named follows from whether the benchmark's requirement held, which is the recording runner's load: it is
   * taken out only where the two recordings measured different outcomes, and compared where they measured the same one.
   */
  requirement?: boolean;
  /** Why it depends on the machine that recorded. */
  reason: string;
}

/** The entries, each with how many pointers it has taken out so far. */
export class Removals {
  private readonly entries: readonly MachineDependent[];
  private readonly taken: number[];

  constructor(entries: readonly MachineDependent[]) {
    this.entries = entries;
    this.taken = entries.map(() => 0);
  }

  private static names(pattern: string, name: string): boolean {
    if (!pattern.includes('*')) return pattern === name;
    const escaped = pattern.split('*').map((part) => part.replace(/[.+?^${}()|[\]\\]/g, '\\$&'));
    return new RegExp(`^${escaped.join('.*')}$`).test(name);
  }

  /** Whether this entry speaks of this set and exchange, given whether the two recordings measured different outcomes. */
  private applies(entry: MachineDependent, set: string, exchange: string, outcomesDiffer: boolean): boolean {
    if (entry.requirement === true && !outcomesDiffer) return false;
    return (entry.set === '*' || entry.set === set) && Removals.names(entry.exchange, exchange);
  }

  /** Whether an entry says that this exchange is itself the machine's. */
  isTheMachines(set: string, exchange: string, outcomesDiffer: boolean): boolean {
    let found = false;
    for (const [index, entry] of this.entries.entries()) {
      if (entry.itself !== true || !this.applies(entry, set, exchange, outcomesDiffer)) continue;
      this.taken[index] = (this.taken[index] ?? 0) + 1;
      found = true;
    }
    return found;
  }

  /** `outline` without what the entries for this set and exchange name. */
  from(set: string, exchange: string, outline: Outline, outcomesDiffer: boolean): Outline {
    const kept: Outline = {};
    for (const [pointer, found] of Object.entries(outline)) {
      let removed = false;
      for (const [index, entry] of this.entries.entries()) {
        if (entry.itself === true || entry.pointer === undefined) continue;
        if (!this.applies(entry, set, exchange, outcomesDiffer)) continue;
        if (pointer !== entry.pointer && !pointer.startsWith(`${entry.pointer}/`)) continue;
        this.taken[index] = (this.taken[index] ?? 0) + 1;
        removed = true;
      }
      if (!removed) kept[pointer] = found;
    }
    return kept;
  }

  /**
   * The entries that took nothing out of any outline handed to `from`. An entry for an exchange itself is not held
   * to this: whether such an exchange is in a recording is the hardware of the machine that made it. Nor is an entry
   * for the `requirement`: whether two recordings measured different outcomes is the runners' doing, and the gate's own
   * tests hold each such entry to being needed instead.
   */
  unused(): MachineDependent[] {
    return this.entries.filter((entry, index) => entry.itself !== true && entry.requirement !== true && this.taken[index] === 0);
  }
}

const listed = (words: readonly string[]): string => (words.length === 0 ? 'nothing' : words.join(', '));

function compareFound(committed: Found, now: Found): string | undefined {
  if (committed.types.join() !== now.types.join()) return `the committed set holds ${listed(committed.types)} here, and now it is ${listed(now.types)}`;
  if (committed.words.join() !== now.words.join()) {
    const gone = committed.words.filter((word) => !now.words.includes(word));
    const come = now.words.filter((word) => !committed.words.includes(word));
    return `of the contract's words, the committed set holds ${listed(gone)} here that is not said now, and now ${listed(come)} is said that the committed set does not hold`;
  }
  return undefined;
}

function compareOutlines(set: string, exchange: string, committed: Outline, now: Outline, into: Difference[]): void {
  for (const pointer of [...new Set([...Object.keys(committed), ...Object.keys(now)])].sort()) {
    const was = committed[pointer];
    const is = now[pointer];
    // A member below one that is itself missing says nothing new.
    const parent = pointer.slice(0, pointer.lastIndexOf('/'));
    if ((was === undefined || is === undefined) && pointer !== '' && (committed[parent] === undefined || now[parent] === undefined)) continue;
    const shown = pointer === '' ? '(the whole body)' : pointer;
    if (was === undefined) into.push({ set, exchange, pointer: shown, says: 'is sent now, and the committed set does not hold it' });
    else if (is === undefined) into.push({ set, exchange, pointer: shown, says: 'is in the committed set, and is not sent now' });
    else {
      const says = compareFound(was, is);
      if (says !== undefined) into.push({ set, exchange, pointer: shown, says });
    }
  }
}

/** Every place where `committed` and `now` differ, after `removals` took out what depends on the machine. */
export function compare(recordedThen: NormalSet, recordedNow: NormalSet, removals: Removals): Difference[] {
  const set = recordedThen.set;
  const differences: Difference[] = [];
  // What follows from the benchmark's requirement is left to the runner's load only where both recordings measured
  // it and their outcomes differ: a recording that no longer says whether it held is compared whole.
  const measuredThen = recordedThen.outcome ?? [];
  const measuredNow = recordedNow.outcome ?? [];
  const outcomesDiffer = measuredThen.length > 0 && measuredNow.length > 0 && measuredThen.join() !== measuredNow.join();
  // An exchange the flow makes only where the machine has the hardware for it is left out of both.
  const without = (from: NormalSet): NormalSet => ({ ...from, exchanges: from.exchanges.filter((one) => !removals.isTheMachines(set, one.name, outcomesDiffer)) });
  const committed = without(recordedThen);
  const now = without(recordedNow);
  const then = new Map(committed.exchanges.map((one) => [one.name, one]));
  const today = new Map(now.exchanges.map((one) => [one.name, one]));

  for (const one of committed.exchanges) {
    if (!today.has(one.name)) differences.push({ set, exchange: one.name, says: `is in the committed set (${one.line}), and the flow does not record it now` });
  }
  for (const one of now.exchanges) {
    if (!then.has(one.name)) differences.push({ set, exchange: one.name, says: `is recorded now (${one.line}), and the committed set does not hold it` });
  }
  const shared = (from: NormalSet, other: Map<string, unknown>): string[] => from.exchanges.map((one) => one.name).filter((name) => other.has(name));
  const before = shared(committed, today);
  const after = shared(now, then);
  const moved = before.findIndex((name, index) => after[index] !== name);
  if (moved !== -1) {
    differences.push({ set, exchange: before[moved] ?? '', says: `is followed by other exchanges now: the order of the flow changed (now ${after[moved] ?? 'nothing'} is at its place)` });
  }

  for (const was of committed.exchanges) {
    const is = today.get(was.name);
    if (is === undefined) continue;
    if (was.line !== is.line) differences.push({ set, exchange: was.name, says: `was "${was.line}" and is now "${is.line}"` });
    if ((was.body === undefined) !== (is.body === undefined)) {
      differences.push({ set, exchange: was.name, says: was.body === undefined ? 'has a JSON body now, and had none' : 'had a JSON body, and has none now' });
    } else if (was.body !== undefined && is.body !== undefined) {
      compareOutlines(set, was.name, removals.from(set, was.name, was.body, outcomesDiffer), removals.from(set, was.name, is.body, outcomesDiffer), differences);
    }
    if (was.sent !== undefined && is.sent !== undefined) compareOutlines(set, `${was.name} (the body sent)`, was.sent, is.sent, differences);
    else if ((was.sent === undefined) !== (is.sent === undefined)) differences.push({ set, exchange: was.name, says: 'is sent with a body in one recording and with none in the other' });
  }

  if ((committed.stream === undefined) !== (now.stream === undefined)) {
    differences.push({ set, exchange: 'stream', says: 'is recorded in one of the two and not in the other' });
  } else if (committed.stream !== undefined && now.stream !== undefined) {
    const names = [...new Set([...Object.keys(committed.stream.events), ...Object.keys(now.stream.events)])].sort();
    for (const name of names) {
      const was = committed.stream.events[name];
      const is = now.stream.events[name];
      const exchange = `stream:${name}`;
      if (was === undefined) differences.push({ set, exchange, says: 'is an event sent now that the committed stream does not hold' });
      else if (is === undefined) differences.push({ set, exchange, says: 'is an event of the committed stream that is not sent now' });
      else compareOutlines(set, exchange, removals.from(set, exchange, was, outcomesDiffer), removals.from(set, exchange, is, outcomesDiffer), differences);
    }
    const states = (runs: string[][]): string => runs.map((run, index) => `run #${String(index + 1)}: ${run.join(' → ')}`).join('; ');
    if (states(committed.stream.runs) !== states(now.stream.runs)) {
      differences.push({ set, exchange: 'stream', says: `the runs entered other states: the committed stream has ${states(committed.stream.runs)}, and now ${states(now.stream.runs)}` });
    }
  }
  return differences;
}

/** A difference, as the gate prints it. */
export function sentence(difference: Difference): string {
  return `${difference.set} / ${difference.exchange}${difference.pointer === undefined ? '' : ` ${difference.pointer}`}: ${difference.says}`;
}
