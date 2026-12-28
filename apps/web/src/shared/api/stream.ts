// SPDX-License-Identifier: Apache-2.0
// The event stream, read with `fetch` (spec F13, D-F13-9).
//
// The browser's own reader for server-sent events cannot send a header, so it cannot be used
// against a server that takes its credential in a header and nowhere else. This is the framing
// of spec F12 (D-F12-18), decoded from a response body in whatever pieces the network delivers.

import { address, classify, json, requestInit, type Fetch, type Refusal } from './client';
import { answered, maySend } from './session';
import type { Hello } from './fire-v1.gen';
import type { ForwarderReason } from './forwarder-document';

/** One thing the stream said: an event, or a comment line, which is a sign of life and no more. */
export type Frame =
  | { kind: 'event'; event: string; data: string; id: string | null }
  | { kind: 'comment'; text: string };

/** An event as the view keeps it. `data` is the text that was sent; nothing is made of it here. */
export interface StreamEvent {
  event: string;
  id: string | null;
  data: string;
}

/** Decodes the bytes of a stream into frames, whatever the size of the chunks. */
export class FrameDecoder {
  private readonly text = new TextDecoder('utf-8');
  private pending = '';
  private event = '';
  private data: string[] = [];
  private id: string | null = null;

  feed(chunk: Uint8Array): Frame[] {
    this.pending += this.text.decode(chunk, { stream: true });
    const frames: Frame[] = [];
    for (;;) {
      const end = this.pending.search(/\r\n|\n|\r/);
      if (end === -1) break;
      // A lone carriage return at the very end may be the first half of a line break.
      if (this.pending[end] === '\r' && end === this.pending.length - 1) break;
      const line = this.pending.slice(0, end);
      this.pending = this.pending.slice(end + (this.pending.startsWith('\r\n', end) ? 2 : 1));
      const frame = this.line(line);
      if (frame !== undefined) frames.push(frame);
    }
    return frames;
  }

  private line(line: string): Frame | undefined {
    if (line === '') {
      // A blank line ends a frame. One with no field in it was only the end of a comment.
      if (this.event === '' && this.data.length === 0 && this.id === null) return undefined;
      const frame: Frame = {
        kind: 'event',
        event: this.event === '' ? 'message' : this.event,
        data: this.data.join('\n'),
        id: this.id
      };
      this.event = '';
      this.data = [];
      this.id = null;
      return frame;
    }
    if (line.startsWith(':')) return { kind: 'comment', text: line.slice(1).trim() };
    const colon = line.indexOf(':');
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? '' : line.slice(colon + 1);
    if (value.startsWith(' ')) value = value.slice(1);
    if (field === 'event') this.event = value;
    else if (field === 'data') this.data.push(value);
    else if (field === 'id') this.id = value;
    // Any other field is one this reader does not know, and is ignored as the framing asks.
    return undefined;
  }
}

/** The comment the server sends before it ends a stream that has lived its time. */
const LIFETIME_REACHED = 'lifetime reached';
/** How long the reader waits before it asks again, by how many times in a row it has failed. */
export const WAITS_MS = [1_000, 2_000, 5_000, 10_000] as const;
/** Silence for longer than this many heartbeats is a dead stream. */
const SILENT_HEARTBEATS = 3;

/** Why the reader is waiting before it asks again. */
export type WaitingFor =
  /** The stream ended without the server saying it had lived its time. */
  | 'ended'
  /** The stream said nothing for longer than three heartbeats. */
  | 'silent'
  /** What arrived was not a stream of this contract: its first event was not `hello`. */
  | 'not_a_stream'
  /** Fire says it has too many streams or connections open. */
  | 'overloaded'
  /** Fire is not answering. */
  | 'unreachable';

export type StreamState =
  | { kind: 'connecting' }
  | { kind: 'open'; hello: Hello; openedAt: number; lastSignAt: number }
  | {
      kind: 'waiting';
      why: WaitingFor;
      /** Who said Fire is not answering, when that is why. */
      saidBy: 'forwarder' | 'browser' | null;
      reason: ForwarderReason | null;
      message: string | null;
      refusal: Refusal | null;
      againInMs: number;
    }
  | { kind: 'refused'; refusal: Refusal }
  | { kind: 'unexpected'; status: number }
  | { kind: 'stopped' };

export interface StreamHandlers {
  state(state: StreamState): void;
  event(event: StreamEvent): void;
}

/** What the reader needs from its surroundings; a test supplies its own. */
export interface StreamClock {
  now(): number;
  wait(ms: number, signal: AbortSignal): Promise<void>;
}

const realClock: StreamClock = {
  now: () => Date.now(),
  wait: (ms, signal) =>
    new Promise((resolve) => {
      const timer = setTimeout(resolve, ms);
      signal.addEventListener('abort', () => {
        clearTimeout(timer);
        resolve();
      });
    })
};

function isHello(value: unknown): value is Hello {
  if (typeof value !== 'object' || value === null) return false;
  const { api_version, heartbeat_s, lifetime_s } = value as Record<string, unknown>;
  return typeof api_version === 'string' && typeof heartbeat_s === 'number' && typeof lifetime_s === 'number';
}

type Ended =
  | { how: 'lifetime' }
  | { how: 'waiting'; state: Extract<StreamState, { kind: 'waiting' }> }
  | { how: 'final'; state: Extract<StreamState, { kind: 'refused' | 'unexpected' }> };

/**
 * Holds the stream open until `stop` is called: reads it, says what state it is in, hands on
 * every event after `hello`, and connects again as D-F13-9 lays down.
 */
export function openStream(
  handlers: StreamHandlers,
  options: { fetch?: Fetch; clock?: StreamClock } = {}
): { stop(): void } {
  const stopping = new AbortController();
  const clock = options.clock ?? realClock;
  const path = address('/fire/v1/events');

  const waiting = (
    why: WaitingFor,
    more: Partial<Extract<StreamState, { kind: 'waiting' }>> = {}
  ): Extract<StreamState, { kind: 'waiting' }> => ({
    kind: 'waiting',
    why,
    saidBy: null,
    reason: null,
    message: null,
    refusal: null,
    againInMs: 0,
    ...more
  });

  async function once(): Promise<Ended> {
    const attempt = new AbortController();
    const abort = (): void => attempt.abort();
    stopping.signal.addEventListener('abort', abort);
    let silence: ReturnType<typeof setTimeout> | undefined;
    let wentSilent = false;
    try {
      // Once the session has ended the page asks for nothing more, the stream included.
      if (!maySend()) return { how: 'final', state: { kind: 'unexpected', status: 0 } };
      let response: Response;
      try {
        response = await (options.fetch ?? fetch)(path ?? '', requestInit('text/event-stream', attempt.signal));
      } catch {
        return { how: 'waiting', state: waiting('unreachable', { saidBy: 'browser' }) };
      }
      answered(response.status);
      const type = response.headers.get('content-type') ?? '';
      if (!response.ok || !type.startsWith('text/event-stream') || response.body === null) {
        const outcome = classify(response.status, await json(response));
        if (outcome.kind === 'unreachable') {
          return {
            how: 'waiting',
            state: waiting('unreachable', { saidBy: outcome.saidBy, reason: outcome.reason, message: outcome.message })
          };
        }
        if (outcome.kind === 'refused') {
          // "Too many" passes; every other refusal would be the same answer again.
          if (outcome.refusal.code === 'overloaded') {
            return { how: 'waiting', state: waiting('overloaded', { refusal: outcome.refusal }) };
          }
          return { how: 'final', state: outcome };
        }
        return { how: 'final', state: outcome };
      }

      const reader = response.body.getReader();
      const decoder = new FrameDecoder();
      let hello: Hello | undefined;
      let openedAt = 0;
      let lifetimeReached = false;
      const alive = (): void => {
        if (hello === undefined) return;
        clearTimeout(silence);
        silence = setTimeout(() => {
          wentSilent = true;
          attempt.abort();
        }, hello.heartbeat_s * SILENT_HEARTBEATS * 1000);
        handlers.state({ kind: 'open', hello, openedAt, lastSignAt: clock.now() });
      };
      for (;;) {
        let chunk: ReadableStreamReadResult<Uint8Array>;
        try {
          chunk = await reader.read();
        } catch {
          break;
        }
        if (chunk.done) break;
        for (const frame of decoder.feed(chunk.value)) {
          if (frame.kind === 'comment') {
            if (frame.text === LIFETIME_REACHED) lifetimeReached = true;
            continue;
          }
          if (hello === undefined) {
            let data: unknown;
            try {
              data = JSON.parse(frame.data);
            } catch {
              data = undefined;
            }
            if (frame.event !== 'hello' || !isHello(data)) {
              attempt.abort();
              return { how: 'waiting', state: waiting('not_a_stream') };
            }
            hello = data;
            openedAt = clock.now();
            continue;
          }
          handlers.event({ event: frame.event, id: frame.id, data: frame.data });
        }
        alive();
      }
      if (hello === undefined) return { how: 'waiting', state: waiting('not_a_stream') };
      if (lifetimeReached) return { how: 'lifetime' };
      return { how: 'waiting', state: waiting(wentSilent ? 'silent' : 'ended') };
    } finally {
      clearTimeout(silence);
      stopping.signal.removeEventListener('abort', abort);
    }
  }

  async function run(): Promise<void> {
    let failures = 0;
    while (!stopping.signal.aborted) {
      handlers.state({ kind: 'connecting' });
      const ended = await once();
      if (stopping.signal.aborted) break;
      if (ended.how === 'lifetime') {
        failures = 0;
        continue;
      }
      if (ended.how === 'final') {
        handlers.state(ended.state);
        return;
      }
      // A stream that had opened was not a failure to connect: the count starts again.
      if (ended.state.why === 'ended' || ended.state.why === 'silent') failures = 0;
      const againInMs = WAITS_MS[Math.min(failures, WAITS_MS.length - 1)] ?? 10_000;
      failures += 1;
      handlers.state({ ...ended.state, againInMs });
      await clock.wait(againInMs, stopping.signal);
    }
    handlers.state({ kind: 'stopped' });
  }

  void run();
  return { stop: () => stopping.abort() };
}
