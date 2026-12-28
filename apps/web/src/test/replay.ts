// SPDX-License-Identifier: Apache-2.0
// Flows replayed the way a person clicks (spec F13, D-F13-53).
//
// A `fetch` that answers each request with the next answer recorded for its method and its route,
// in the order they were recorded, and writes down every request the recording does not have and
// every `POST` whose body differs from the recorded one: a flow test reads `problems` at its end,
// so each test proves both directions — the page draws what Fire sent, and sends what Fire was sent.
// A route asked for again after its recorded answers ran out gets its last one, as a page reading
// a document again gets the same document; a command sent more often than it was recorded is a
// problem.
//
// The recorded stream is fed in its bytes, each piece once the page has sent as many commands as
// the recorder had when it arrived (`stream.marks`), so an event reaches the page at the point of
// the flow it was sent at, however often the page reads its documents in between.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import type { Fetch } from '../shared/api/client';
import type { Exchange, Recording } from './recordings';

/** Where the recorded sets are. A test of the replay itself names another folder. */
const FIXTURES = `${resolve(dirname(fileURLToPath(import.meta.url)), '../../fixtures')}/`;

/** One exchange of a flow: what `Exchange` holds, and the body a `POST` carried. */
export interface FlowExchange extends Exchange {
  /** The file the request's body was written to, beside the answer's. Absent: no body was sent. */
  body_file?: string | null;
}

/** A recording of a flow: its exchanges, and how far into the stream each exchange had been answered. */
export interface FlowRecording extends Omit<Recording, 'exchanges'> {
  exchanges: FlowExchange[];
  /** The stream recorded alongside: its file, and for each byte offset how many commands had been sent when it arrived. */
  stream?: { file: string; marks: { offset: number; after: number }[] } | null;
  /** The one field the recorder replaces (D-F13-52), named. */
  replaced?: { exchange: string; field: string; with: string }[];
}

/** What is written down about one request the page sent. */
export interface Asked {
  method: string;
  path: string;
  body: string | undefined;
}

const pathOf = (input: RequestInfo | URL): string => (typeof input === 'string' ? input : input instanceof URL ? `${input.pathname}${input.search}` : input.url);

/** Two bodies are the same when they hold the same JSON, whatever the order of a document's fields; otherwise the same text. */
export function sameBody(sent: string | undefined, recorded: string | undefined): boolean {
  if (sent === undefined || recorded === undefined) return sent === recorded;
  const order = (value: unknown): unknown =>
    Array.isArray(value)
      ? value.map(order)
      : value !== null && typeof value === 'object'
        ? Object.fromEntries(
            Object.entries(value as Record<string, unknown>)
              .sort(([one], [other]) => (one < other ? -1 : 1))
              .map(([key, inner]) => [key, order(inner)])
          )
        : value;
  try {
    return JSON.stringify(order(JSON.parse(sent))) === JSON.stringify(order(JSON.parse(recorded)));
  } catch {
    return sent === recorded;
  }
}

export function replayFlow(set: string, root: string = FIXTURES): { fetch: Fetch; asked: Asked[]; problems: string[] } {
  const at = `${root}${set}/`;
  const recorded = JSON.parse(readFileSync(`${at}recording.json`, 'utf8')) as FlowRecording;
  const exchanges = recorded.exchanges.filter((one) => one.to === 'forwarder');
  const bodyOf = (exchange: FlowExchange): string | undefined =>
    exchange.body_file === undefined || exchange.body_file === null ? undefined : readFileSync(`${at}${exchange.body_file}`, 'utf8');
  const answer = (exchange: FlowExchange): Response => {
    const body = new Uint8Array(readFileSync(`${at}${exchange.file}`));
    return new Response(body.length === 0 ? null : body, {
      status: exchange.status,
      headers: exchange.content_type === null ? {} : { 'content-type': exchange.content_type }
    });
  };
  const used = new Set<FlowExchange>();
  const asked: Asked[] = [];
  const problems: string[] = [];
  // How many commands the page has sent: what the stream's marks count.
  let answered = 0;

  // The stream: its bytes, released as the flow reaches the point each piece arrived at.
  const stream = recorded.stream ?? undefined;
  const streamBytes = stream === undefined ? undefined : new Uint8Array(readFileSync(`${at}${stream.file}`));
  const feeders: (() => void)[] = [];
  const opened = (): Response => {
    let sent = 0;
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        const feed = (): void => {
          if (streamBytes === undefined || stream === undefined) return;
          const reached = stream.marks.filter((mark) => mark.after <= answered).reduce((end, mark) => Math.max(end, mark.offset), 0);
          if (reached > sent) {
            controller.enqueue(streamBytes.slice(sent, reached));
            sent = reached;
          }
        };
        feeders.push(feed);
        feed();
      }
    });
    return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } });
  };

  const fetch: Fetch = (input, init) => {
    const path = pathOf(input);
    const method = init?.method ?? 'GET';
    const body = typeof init?.body === 'string' ? init.body : undefined;
    asked.push({ method, path, body });
    if (method === 'GET' && path === '/fire/v1/events' && streamBytes !== undefined) return Promise.resolve(opened());
    const same = exchanges.filter((one) => one.method === method && one.path === path);
    if (same.length === 0) {
      problems.push(`${method} ${path} is not in the recording ${set}`);
      return Promise.reject(new Error(`the set ${set} holds no recording of ${method} ${path}`));
    }
    let next = same.find((one) => !used.has(one));
    if (next === undefined) {
      if (method !== 'GET') {
        problems.push(`${method} ${path} was sent more often than the recording ${set} holds`);
        return Promise.reject(new Error(`the set ${set} holds no further ${method} ${path}`));
      }
      next = same.at(-1) as FlowExchange;
    }
    used.add(next);
    if (method !== 'GET' && !sameBody(body, bodyOf(next))) {
      problems.push(`${method} ${path} sent ${body ?? 'no body'}, and the recording holds ${bodyOf(next) ?? 'no body'}`);
    }
    if (method !== 'GET') answered += 1;
    // What arrived on the stream after this command arrives now.
    queueMicrotask(() => {
      for (const feed of feeders) feed();
    });
    return Promise.resolve(answer(next));
  };
  return { fetch, asked, problems };
}
