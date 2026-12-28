// SPDX-License-Identifier: Apache-2.0
// The normal form of a recorded set (spec F20, D-F20-49).
//
// A committed set and the same flow recorded again were made on other machines, at other times,
// with other ids: their bytes cannot be compared. Both are reduced to what the flow says of the
// contract and not of the day it was recorded:
//
//   the exchanges   in order — name, method, path, status, content type; in a path an id is its
//                   kind and the order it first appeared in (`run_#1`), and a moment is `<time>`;
//   a JSON body     its outline — every pointer with the JSON types found there, array positions
//                   as `*` — and at each pointer the contract's words found there: a code in upper
//                   case, or a word of one of the contract's closed vocabularies;
//   the stream      the events that occurred, each one's outline under its name, and for each run
//                   the states it entered, in order.
//
// What a recording holds of the instant it was made, and not of the flow, is left out (D-F20-54):
// two recordings of one flow on one machine differ there, by how fast the machine was that minute.
//
//   an answer `202`     is, in the contract's own words, "the record as it is stored now" while
//                       the work goes on: which state the run had reached, which members it had
//                       gained. Its line is compared and its body is not; what the flow reads once
//                       the work has ended is.
//   `status`, `services` on the stream carry a whole document as it stood when Fire next looked:
//                       two changes may be one event, and a change undone within a short flow may
//                       be none. They are not compared; the documents are, where the flow reads them.
//   `sample`            is sent by the clock: whether one falls into a flow, and whether the machine
//                       was free enough to be read, is the moment's doing. It is not compared.
//
// Whether the benchmark's requirement held is the runner's load too (D-F20-57). The normal form
// keeps it as the set's `outcome`, so that the comparison can tell two recordings that measured
// different outcomes from two that measured the same one.
//
// Nothing here reads a clock or a machine: the same folder gives the same normal form anywhere.

import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPOSITORY = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');

/** What is found at one pointer of a document: the JSON types, and the contract's words. */
export interface Found {
  types: string[];
  words: string[];
}

/** A document's outline: each pointer, in the order of its text, with what is found there. */
export type Outline = Record<string, Found>;

export interface NormalExchange {
  name: string;
  /** `name method path status content-type`, ids and moments replaced. */
  line: string;
  /** The answer's outline, where the answer is JSON and not the record of work just started. */
  body?: Outline;
  /** The outline of the body a command sent. */
  sent?: Outline;
}

export interface NormalStream {
  /** Each event that occurred, by its name, with the outline of everything sent under that name; the moment's events are left out. */
  events: Record<string, Outline>;
  /** For each run, in the order the runs first appeared, the states it entered. */
  runs: string[][];
}

export interface NormalSet {
  set: string;
  exchanges: NormalExchange[];
  stream?: NormalStream;
  /**
   * Whether the benchmark's requirement held, as the set's answers say it: each value of `held` in a `require` member,
   * once, sorted. Empty where the set measured no benchmark. It is the runner's load (D-F20-57).
   */
  outcome?: string[];
}

/** An id of the contract: a kind, and twenty-six characters of its alphabet (F01). */
const ID = /\b([a-z]{2,8})_[0-9A-HJKMNP-TV-Z]{26}\b/g;
/** A moment, as the contract writes one. */
const MOMENT = /\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z/g;
/** A day, as the contract writes one. */
const DAY = /\b\d{4}-\d{2}-\d{2}\b/g;
/** A code: upper case, as every reason code and state of the contract is written. */
const CODE = /^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/;
/** The answer that says work was started, with the record as it stood at that instant. */
const ACCEPTED = 202;
/**
 * The events that are the moment's and not the flow's: a whole document as it stood when Fire next looked
 * (`status`, `services`), and the machine's readings, sent by the clock (`sample`). Not part of a flow's normal form.
 */
const OF_THE_MOMENT: readonly string[] = ['status', 'services', 'sample'];

/** Every word of a closed vocabulary of the contract: each `const` and each `enum` of the server's OpenAPI document. */
export function contractWords(document: unknown = JSON.parse(readFileSync(join(REPOSITORY, 'crates', 'fire-server', 'openapi', 'fire-v1.json'), 'utf8'))): Set<string> {
  const words = new Set<string>();
  const walk = (value: unknown): void => {
    if (Array.isArray(value)) {
      for (const one of value) walk(one);
    } else if (value !== null && typeof value === 'object') {
      for (const [name, one] of Object.entries(value)) {
        if (name === 'enum' && Array.isArray(one)) for (const word of one) if (typeof word === 'string') words.add(word);
        if (name === 'const' && typeof one === 'string') words.add(one);
        walk(one);
      }
    }
  };
  walk(document);
  return words;
}

/** Ids numbered by kind in the order they first appear: one numbering for a whole set. */
export class Ids {
  private readonly seen = new Map<string, string>();
  private readonly counts = new Map<string, number>();

  /** `text` with each id replaced by its kind and its number, and each moment by `<time>`. */
  numbered(text: string): string {
    return text
      .replace(ID, (id, kind: string) => {
        let name = this.seen.get(id);
        if (name === undefined) {
          const count = (this.counts.get(kind) ?? 0) + 1;
          this.counts.set(kind, count);
          name = `${kind}_#${String(count)}`;
          this.seen.set(id, name);
        }
        return name;
      })
      .replace(MOMENT, '<time>');
  }
}

/** The name of a member, where a document is keyed by an id, a moment or a day: by its kind alone. */
function memberName(name: string): string {
  return name.replace(ID, (_id, kind: string) => `${kind}_*`).replace(MOMENT, '<time>').replace(DAY, '<day>');
}

function typeOf(value: unknown): string {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'array';
  return typeof value;
}

/** Adds what `value` holds to `into`, under `pointer` and below it. */
function gather(value: unknown, pointer: string, words: ReadonlySet<string>, into: Map<string, { types: Set<string>; words: Set<string> }>): void {
  let found = into.get(pointer);
  if (found === undefined) {
    found = { types: new Set(), words: new Set() };
    into.set(pointer, found);
  }
  found.types.add(typeOf(value));
  if (typeof value === 'string') {
    if (CODE.test(value) || words.has(value)) found.words.add(value);
  } else if (Array.isArray(value)) {
    for (const one of value) gather(one, `${pointer}/*`, words, into);
  } else if (value !== null && typeof value === 'object') {
    for (const [name, one] of Object.entries(value)) gather(one, `${pointer}/${memberName(name).replaceAll('~', '~0').replaceAll('/', '~1')}`, words, into);
  }
}

function outlined(gathered: Map<string, { types: Set<string>; words: Set<string> }>): Outline {
  const outline: Outline = {};
  for (const pointer of [...gathered.keys()].sort()) {
    const found = gathered.get(pointer);
    if (found !== undefined) outline[pointer] = { types: [...found.types].sort(), words: [...found.words].sort() };
  }
  return outline;
}

/** The outline of one document, or of several taken together. */
export function outlineOf(documents: readonly unknown[], words: ReadonlySet<string>): Outline {
  const gathered = new Map<string, { types: Set<string>; words: Set<string> }>();
  for (const document of documents) gather(document, '', words, gathered);
  return outlined(gathered);
}

/** The events of a recorded stream: each one's name and what it carried. */
export function eventsOf(stream: string): { event: string; data: string }[] {
  const events: { event: string; data: string }[] = [];
  for (const block of stream.split(/\r?\n\r?\n/)) {
    let event: string | undefined;
    const data: string[] = [];
    for (const line of block.split(/\r?\n/)) {
      if (line.startsWith('event:')) event = line.slice('event:'.length).trim();
      else if (line.startsWith('data:')) data.push(line.slice('data:'.length).replace(/^ /, ''));
    }
    // A block without a name is a comment or a piece cut off when the recording ended.
    if (event !== undefined) events.push({ event, data: data.join('\n') });
  }
  return events;
}

/** The normal form of a recorded stream. */
export function normalStream(stream: string, words: ReadonlySet<string>): NormalStream {
  const byName = new Map<string, unknown[]>();
  const runs = new Map<string, string[]>();
  for (const { event, data } of eventsOf(stream)) {
    if (OF_THE_MOMENT.includes(event)) continue;
    let document: unknown;
    try {
      document = JSON.parse(data);
    } catch {
      // The last event of a recording may be cut off in the middle; it is counted by its name.
      document = undefined;
    }
    const held = byName.get(event) ?? [];
    if (document !== undefined) held.push(document);
    byName.set(event, held);
    if (event === 'state_entered' && document !== null && typeof document === 'object') {
      const { run_id: run, state } = document as { run_id?: unknown; state?: unknown };
      if (typeof run === 'string' && typeof state === 'string') runs.set(run, [...(runs.get(run) ?? []), state]);
    }
  }
  const events: Record<string, Outline> = {};
  for (const name of [...byName.keys()].sort()) events[name] = outlineOf(byName.get(name) ?? [], words);
  return { events, runs: [...runs.values()] };
}

interface RecordedExchange {
  name: string;
  file: string;
  body_file?: string | null;
  method: string;
  path: string;
  status: number;
  content_type: string | null;
}

interface Recorded {
  set: string;
  exchanges: RecordedExchange[];
  stream?: { file: string } | null;
}

function json(file: string): unknown {
  return JSON.parse(readFileSync(file, 'utf8'));
}

/** Adds each value of `held` in a `require` member of `value`, at any depth, to `into`. */
function outcomesIn(value: unknown, into: Set<string>): void {
  if (Array.isArray(value)) {
    for (const one of value) outcomesIn(one, into);
  } else if (value !== null && typeof value === 'object') {
    for (const [name, one] of Object.entries(value)) {
      if (name === 'require' && one !== null && typeof one === 'object') {
        const { held } = one as { held?: unknown };
        if (typeof held === 'string') into.add(held);
      }
      outcomesIn(one, into);
    }
  }
}

/** The normal form of the set recorded in `folder`. */
export function normalSet(folder: string, words: ReadonlySet<string> = contractWords()): NormalSet {
  const index = join(folder, 'recording.json');
  if (!existsSync(index)) throw new Error(`${folder} holds no recording.json: the set was not recorded`);
  const recorded = json(index) as Recorded;
  const ids = new Ids();
  const outcomes = new Set<string>();
  const exchanges = recorded.exchanges.map((one): NormalExchange => {
    // The content type without its parameters: what kind of body, not how it was encoded.
    const kind = one.content_type === null ? 'none' : (one.content_type.split(';')[0] ?? '').trim();
    const normal: NormalExchange = { name: one.name, line: `${one.name} ${one.method} ${ids.numbered(one.path)} ${String(one.status)} ${kind}` };
    if (kind === 'application/json' && one.status !== ACCEPTED) {
      const answer = json(join(folder, one.file));
      normal.body = outlineOf([answer], words);
      outcomesIn(answer, outcomes);
    }
    if (typeof one.body_file === 'string') normal.sent = outlineOf([json(join(folder, one.body_file))], words);
    return normal;
  });
  const set: NormalSet = { set: recorded.set, exchanges, outcome: [...outcomes].sort() };
  if (recorded.stream !== undefined && recorded.stream !== null) set.stream = normalStream(readFileSync(join(folder, recorded.stream.file), 'utf8'), words);
  return set;
}
