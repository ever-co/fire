// SPDX-License-Identifier: Apache-2.0
// The waits of the flow `dash-served`, run over its own committed set in place of a server (spec F20, D-F20-49).
//
// Fire answers an act on an engine with `202` before it has carried it out, and the engine's documents say what
// stood before until it has. Here every wait is first given that earlier document, as a busy machine gives it, so a
// wait that takes it for the act's end is caught every time and not now and then.

import { beforeAll, describe, expect, it } from 'vitest';

import { document, recording, type Exchange } from '../src/test/recordings.ts';
import { FLOWS, type Recorder } from './flows.ts';

const SET = 'dash-served';
const EXCHANGES = recording(SET).exchanges;

const asked: string[] = [];
const metTooEarly: string[] = [];
const neverMet: string[] = [];

const line = (name: string, method: string, path: string): string => `${name}: ${method} ${path}`;

/** The set's next exchange, as the flow asks for it. */
function next(name: string, method: string, path: string): Exchange {
  const exchange = EXCHANGES[asked.length];
  asked.push(line(name, method, path));
  if (exchange === undefined) throw new Error(`the flow asks for more than the set ${SET} holds: ${name}`);
  return exchange;
}

const recorder: Recorder = {
  get: (name, path) => Promise.resolve(document(SET, next(name, 'GET', path).name)),
  post(name, path) {
    const exchange = next(name, 'POST', path);
    return Promise.resolve({ status: exchange.status, document: document(SET, exchange.name) });
  },
  together: () => Promise.reject(new Error(`${SET} sends no command twice`)),
  pause: () => Promise.reject(new Error(`${SET} has no pause`)),
  // A run and an operation are begun before their command is answered, so the status and the run are never late.
  waitFor: () => Promise.resolve({ state: '' }),
  waitForRun: () => Promise.resolve(),
  waitUntil(what, path, holds) {
    const reads = (exchange: Exchange): boolean => exchange.method === 'GET' && exchange.path === path;
    const before = EXCHANGES.slice(0, asked.length).findLast(reads);
    const after = EXCHANGES.slice(asked.length).find(reads);
    if (before === undefined || after === undefined) throw new Error(`the set ${SET} does not hold ${String(path)} before and after: ${what}`);
    if (holds(document(SET, before.name))) metTooEarly.push(what);
    const answer = document(SET, after.name);
    if (!holds(answer)) neverMet.push(what);
    return Promise.resolve(answer);
  }
};

describe('the flow dash-served over its committed set', () => {
  beforeAll(async () => {
    await FLOWS[SET]?.(recorder);
  });

  it('goes on from no wait while Fire still says what stood before the act', () => {
    expect(metTooEarly).toEqual([]);
  });

  it('goes on from every wait once the act is carried out', () => {
    expect(neverMet).toEqual([]);
  });

  it('asks for what the set holds, in its order', () => {
    expect(asked).toEqual(EXCHANGES.map((exchange) => line(exchange.name, exchange.method, exchange.path)));
  });
});
