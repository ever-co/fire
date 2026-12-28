// SPDX-License-Identifier: Apache-2.0
// The stream reader, against the bytes a real stream sent (spec F13, A-F13-7).

import { afterEach, describe, expect, it, vi } from 'vitest';

import { bytes, response } from '../../test/recordings';
import type { Fetch } from './client';
import { FrameDecoder, openStream, type Frame, type StreamClock, type StreamEvent, type StreamState } from './stream';
import { settled } from '../../test/wait';

const recorded = (): Uint8Array => bytes('edge-planned', 'events');
const encode = (text: string): Uint8Array => new TextEncoder().encode(text);

const HELLO: Frame = { kind: 'event', event: 'hello', data: '{"api_version":"v1","heartbeat_s":15,"lifetime_s":900}', id: null };
const KEEP_ALIVE: Frame = { kind: 'comment', text: 'keep-alive' };

function decode(chunks: Uint8Array[]): Frame[] {
  const decoder = new FrameDecoder();
  return chunks.flatMap((chunk) => decoder.feed(chunk));
}

describe('the frame decoder', () => {
  it('reads the recorded stream: hello, then a sign of life', () => {
    expect(decode([recorded()])).toEqual([HELLO, KEEP_ALIVE]);
  });

  it('gives the same frames wherever the bytes are cut in two', () => {
    const all = recorded();
    for (let cut = 0; cut <= all.length; cut += 1) {
      expect(decode([all.slice(0, cut), all.slice(cut)]), `cut at ${String(cut)}`).toEqual([HELLO, KEEP_ALIVE]);
    }
  });

  it('gives the same frames one byte at a time', () => {
    expect(decode([...recorded()].map((byte) => Uint8Array.of(byte)))).toEqual([HELLO, KEEP_ALIVE]);
  });

  it('reads an event with an id as the server frames one', () => {
    const frames = decode([encode('id: 7\nevent: some_event\ndata: {"one":"document"}\n\n')]);
    expect(frames).toEqual([{ kind: 'event', event: 'some_event', data: '{"one":"document"}', id: '7' }]);
  });

  it('does not take a comment for an event, nor an unfinished frame for a finished one', () => {
    expect(decode([encode(': keep-alive\n\n: lifetime reached\n\n')])).toEqual([
      KEEP_ALIVE,
      { kind: 'comment', text: 'lifetime reached' }
    ]);
    expect(decode([encode('event: hello\ndata: {}')])).toEqual([]);
  });

  it('keeps a character whole when its bytes arrive in two chunks', () => {
    const whole = encode('event: note\ndata: "café — naïve"\n\n');
    for (let cut = 0; cut <= whole.length; cut += 1) {
      expect(decode([whole.slice(0, cut), whole.slice(cut)])).toEqual([
        { kind: 'event', event: 'note', data: '"café — naïve"', id: null }
      ]);
    }
  });

  it('reads the other two line endings the framing allows', () => {
    expect(decode([encode('event: hello\r\ndata: {}\r\n\r\n')])).toEqual([{ kind: 'event', event: 'hello', data: '{}', id: null }]);
    expect(decode([encode('event: hello\rdata: {}\r\r'), encode('\n')])).toEqual([
      { kind: 'event', event: 'hello', data: '{}', id: null }
    ]);
  });
});

/** A body that sends its chunks and then stays open until the request is ended. */
function held(chunks: Uint8Array[], signal: AbortSignal | null | undefined): ReadableStream<Uint8Array> {
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk);
      signal?.addEventListener('abort', () => controller.error(new DOMException('aborted', 'AbortError')));
    }
  });
}

function streamOf(chunks: Uint8Array[], init?: RequestInit, end = true): Response {
  const body = end
    ? new ReadableStream<Uint8Array>({
        start(controller) {
          for (const chunk of chunks) controller.enqueue(chunk);
          controller.close();
        }
      })
    : held(chunks, init?.signal);
  return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } });
}

/** Runs a reader until it has gone through `until` states, then stops it. */
async function run(fetches: Fetch, until: number): Promise<{ states: StreamState[]; events: StreamEvent[]; waits: number[] }> {
  const states: StreamState[] = [];
  const events: StreamEvent[] = [];
  const waits: number[] = [];
  let finish: () => void = () => undefined;
  const finished = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const clock: StreamClock = {
    now: () => 1_000,
    wait: (ms) => {
      waits.push(ms);
      return Promise.resolve();
    }
  };
  const reader = openStream(
    {
      state(state) {
        states.push(state);
        if (states.length >= until || state.kind === 'refused' || state.kind === 'unexpected') {
          reader.stop();
          finish();
        }
      },
      event: (event) => events.push(event)
    },
    { fetch: fetches, clock }
  );
  await finished;
  return { states, events, waits };
}

describe('the stream reader', () => {
  afterEach(() => vi.useRealTimers());

  it('asks for the stream at its route, as a stream, with no credential', async () => {
    const asked: [string, RequestInit | undefined][] = [];
    const fetches: Fetch = (input, init) => {
      asked.push([String(input), init]);
      return Promise.resolve(streamOf([recorded()], init));
    };
    await run(fetches, 2);
    expect(asked[0]?.[0]).toBe('/fire/v1/events');
    expect(asked[0]?.[1]).toMatchObject({ method: 'GET', headers: { accept: 'text/event-stream' }, credentials: 'omit' });
  });

  it('is open once hello has arrived, with what the server said', async () => {
    const { states } = await run((_input, init) => Promise.resolve(streamOf([recorded()], init)), 2);
    expect(states[0]).toEqual({ kind: 'connecting' });
    expect(states[1]).toEqual({
      kind: 'open',
      hello: { api_version: 'v1', heartbeat_s: 15, lifetime_s: 900 },
      openedAt: 1_000,
      lastSignAt: 1_000
    });
  });

  it('hands on what comes after hello, as it was sent, and never hello itself', async () => {
    const more = encode('id: 1\nevent: state_entered\ndata: {"seq":3,"note":0.10000000000000001}\n\n');
    const { events } = await run((_input, init) => Promise.resolve(streamOf([recorded(), more], init)), 3);
    expect(events).toEqual([{ event: 'state_entered', id: '1', data: '{"seq":3,"note":0.10000000000000001}' }]);
  });

  it('connects again at once when the server says the stream has lived its time', async () => {
    let calls = 0;
    const fetches: Fetch = (_input, init) => {
      calls += 1;
      return Promise.resolve(streamOf([recorded(), encode(': lifetime reached\n\n')], init));
    };
    const { states, waits } = await run(fetches, 8);
    // Every chunk that arrives is a sign of life and says "open" again: one state per run of them.
    const kinds = states.map((state) => state.kind).filter((kind, index, all) => kind !== all[index - 1]);
    expect(kinds.slice(0, 5)).toEqual(['connecting', 'open', 'connecting', 'open', 'connecting']);
    expect(waits).toEqual([]);
    expect(calls).toBeGreaterThanOrEqual(3);
  });

  it('waits before it asks again when the stream simply ends', async () => {
    const { states, waits } = await run((_input, init) => Promise.resolve(streamOf([recorded()], init)), 4);
    expect(states[2]).toMatchObject({ kind: 'waiting', why: 'ended', againInMs: 1_000 });
    expect(states[3]).toEqual({ kind: 'connecting' });
    expect(waits).toEqual([1_000]);
  });

  it('waits longer each time while Fire is not answering, and says who said so', async () => {
    const stopped: Fetch = () => Promise.resolve(response('edge-stopped', 'events'));
    const { states, waits } = await run(stopped, 12);
    const waiting = states.filter((state) => state.kind === 'waiting');
    expect(waiting[0]).toMatchObject({
      why: 'unreachable',
      saidBy: 'forwarder',
      reason: 'SERVER_NOT_REACHABLE',
      message: 'Fire is not answering on this machine. `fire serve` starts it.'
    });
    expect(waits).toEqual([1_000, 2_000, 5_000, 10_000, 10_000, 10_000]);
  });

  it('says the browser said so when the request does not complete', async () => {
    const { states } = await run(() => Promise.reject(new TypeError('Failed to fetch')), 2);
    expect(states[1]).toMatchObject({ kind: 'waiting', why: 'unreachable', saidBy: 'browser' });
  });

  it("stops at a refusal and shows it, in the refuser's words", async () => {
    const refused: Fetch = () => Promise.resolve(response('edge-empty', 'fire-no-token'));
    const { states, waits } = await run(refused, 99);
    expect(states.at(-1)).toEqual({
      kind: 'refused',
      refusal: { by: 'fire', status: 401, code: 'unauthorised', reason: null, message: 'this request is not authorised', exitCode: 41, holder: null, holderPid: null }
    });
    expect(waits).toEqual([]);
  });

  it('waits, and does not stop, when Fire says it has too many streams open', async () => {
    const overloaded: Fetch = () =>
      Promise.resolve(
        new Response(
          '{"error":{"code":"overloaded","exit_code":45,"message":"too many event streams are open","reason":"TOO_MANY_STREAMS"}}',
          { status: 503, headers: { 'content-type': 'application/json; charset=utf-8' } }
        )
      );
    const { states } = await run(overloaded, 3);
    expect(states[1]).toMatchObject({ kind: 'waiting', why: 'overloaded', refusal: { reason: 'TOO_MANY_STREAMS' } });
    expect(states[2]).toEqual({ kind: 'connecting' });
  });

  it('does not take for the stream something whose first event is not hello', async () => {
    const other = encode('event: something\ndata: {}\n\n');
    const { states, events } = await run((_input, init) => Promise.resolve(streamOf([other], init, false)), 2);
    expect(states[1]).toMatchObject({ kind: 'waiting', why: 'not_a_stream' });
    expect(events).toEqual([]);
  });

  it('stops at an answer that is neither a stream nor a refusal', async () => {
    const page: Fetch = () => Promise.resolve(new Response('<!doctype html>', { status: 200, headers: { 'content-type': 'text/html' } }));
    const { states } = await run(page, 99);
    expect(states.at(-1)).toEqual({ kind: 'unexpected', status: 200 });
  });

  it('treats silence for longer than three heartbeats as a dead stream', async () => {
    vi.useFakeTimers();
    const states: StreamState[] = [];
    const clock: StreamClock = { now: () => 0, wait: () => new Promise(() => undefined) };
    const reader = openStream(
      { state: (state) => states.push(state), event: () => undefined },
      { fetch: (_input, init) => Promise.resolve(streamOf([recorded()], init, false)), clock }
    );
    await vi.advanceTimersByTimeAsync(44_000);
    expect(states.at(-1)?.kind).toBe('open');
    await vi.advanceTimersByTimeAsync(2_000);
    expect(states.at(-1)).toMatchObject({ kind: 'waiting', why: 'silent' });
    reader.stop();
  });

  it('ends its request when it is stopped', async () => {
    let signal: AbortSignal | null | undefined;
    const states: StreamState[] = [];
    const reader = openStream(
      { state: (state) => states.push(state), event: () => undefined },
      {
        fetch: (_input, init) => {
          signal = init?.signal;
          return Promise.resolve(streamOf([recorded()], init, false));
        }
      }
    );
    await settled(() => expect(states.at(-1)?.kind).toBe('open'));
    reader.stop();
    await settled(() => expect(states.at(-1)?.kind).toBe('stopped'));
    expect(signal?.aborted).toBe(true);
  });
});
