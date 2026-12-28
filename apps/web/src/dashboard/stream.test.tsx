// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The page asks only where D-F14-7 says (spec F14, A-F14-14): while the `sample` events of a
// whole recorded stream play — one stream's lifetime, as `dash-stream` holds it — the dashboard, open on
// each of its pages, makes no request at all. The documents it reads when it opens are `dash-usage`'s,
// from the same root.

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import type { Fetch } from '../shared/api/client';
import type { MachineProfile, Services, Status } from '../shared/api/fire-v1.gen';
import { all, draw } from '../test/dom';
import { document as recorded, folder, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { PAGES, type Page } from './board';
import { Dashboard } from './Dashboard';

const DOCUMENTS = 'dash-usage';
const STREAM = 'dash-stream';
const MINUTE_MS = 60_000;
const DAY_MS = 24 * 60 * MINUTE_MS;

/** The recorded series a request names, as `system.test.tsx` reads them. */
function seriesFor(url: URL, devices: string[]): string {
  const metric = url.searchParams.get('metric') ?? '';
  const span = new Date(url.searchParams.get('to') ?? '').getTime() - new Date(url.searchParams.get('from') ?? '').getTime();
  const range = span <= 15 * MINUTE_MS ? 'live' : span <= DAY_MS ? 'day' : 'month';
  const device = url.searchParams.get('device');
  if (device !== null) return `series-${range}-${metric}-gpu${String(devices.indexOf(device) + 1)}`;
  return `series-${range}-${metric}`;
}

/** Every event of the recorded stream, as the server sent them, in order. */
const events = (): string[] =>
  readFileSync(`${folder(STREAM)}events.txt`, 'utf8')
    .split('\n\n')
    .filter((block) => block.trim() !== '');

function playing(): { fetch: Fetch; asked: string[]; play: (blocks: string[]) => void } {
  const devices = recorded<MachineProfile>(DOCUMENTS, 'machine').gpus.map((gpu) => gpu.id);
  const plain = replay(DOCUMENTS);
  const asked: string[] = [];
  const encoder = new TextEncoder();
  let play: (blocks: string[]) => void = () => undefined;
  const fetch: Fetch = (input, init) => {
    const url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url, 'http://127.0.0.1');
    asked.push(`${url.pathname}${url.search}`);
    if (url.pathname === '/fire/v1/events') {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          play = (blocks) => {
            for (const block of blocks) controller.enqueue(encoder.encode(`${block}\n\n`));
          };
        }
      });
      return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    }
    if (url.pathname === '/fire/v1/telemetry/series') return Promise.resolve(response(DOCUMENTS, seriesFor(url, devices)));
    if (url.pathname === '/fire/v1/machine') return Promise.resolve(response(DOCUMENTS, 'machine'));
    return plain(input, init);
  };
  return { fetch, asked, play: (blocks) => play(blocks) };
}

describe('the page asks only where D-F14-7 says (A-F14-14)', () => {
  it.each<Page>(PAGES)('%s: a whole stream of samples makes no request', async (page) => {
    const recordedEvents = events();
    const samples = recordedEvents.filter((block) => block.includes('event: sample'));
    expect(samples.length).toBeGreaterThan(0);
    const { fetch, asked, play } = playing();
    const root = draw(() => <Dashboard fetch={fetch} page={page} onSetup={() => undefined} />);
    await settled(() => expect(asked).toContain('/fire/v1/events'));
    // Let the page finish its first reads — no request for half a second — then play the stream.
    await settled(() => expect(all(root, 'main h2').length).toBeGreaterThan(0));
    for (let before = -1; before !== asked.length; ) {
      before = asked.length;
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    const settledAt = asked.length;
    const hello = recordedEvents.filter((block) => block.includes('event: hello'));
    play([...hello, ...samples]);
    // The samples are read through; none of them made the page ask for anything.
    await new Promise((resolve) => setTimeout(resolve, 500));
    expect(asked.slice(settledAt)).toEqual([]);
  });
});

// One stream for as long as the dashboard is open (D-F14-7). A `status` event is a new status, not
// a new reason to connect: the reader that is open stays open, so the `services` event Fire sends
// right after it reaches the page. A dashboard that opened the stream again at every status lost
// what Fire said in between — an instance started from the page stayed "stopped" until it was read
// again — which the browser suite found (spec F20, §9.11).
describe('the dashboard keeps its one stream when the status changes (D-F14-7)', () => {
  const SERVED = 'dash-served';

  it('a status event does not open the stream again, and the services event after it is drawn', async () => {
    const plain = replay(SERVED);
    const encoder = new TextEncoder();
    /** The streams the page opened, in order; one that the page gave up is closed. */
    const streams: { send: (block: string) => void }[] = [];
    const fetch: Fetch = (input, init) => {
      const url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url, 'http://127.0.0.1');
      if (url.pathname === '/fire/v1/events') {
        let open = true;
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            streams.push({
              send(block) {
                if (open) controller.enqueue(encoder.encode(`${block}\n\n`));
              }
            });
            // As a real connection: a reader the page gives up is ended, and hears nothing more.
            init?.signal?.addEventListener('abort', () => {
              open = false;
              controller.error(new DOMException('the page gave the stream up', 'AbortError'));
            });
          }
        });
        return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
      }
      if (url.pathname === '/fire/v1/status') return Promise.resolve(response(SERVED, 'status'));
      if (url.pathname === '/fire/v1/services') return Promise.resolve(response(SERVED, 'board.services'));
      return plain(input, init);
    };
    const root = draw(() => <Dashboard fetch={fetch} page="services" onSetup={() => undefined} />);
    // The instance as it was read: ready, so it may be stopped and not started.
    await settled(() => expect(all(root, '#services .cards > li')).toHaveLength(1));
    expect(all(root, '[data-offer="start"]')).toHaveLength(0);
    await settled(() => expect(streams).toHaveLength(1));
    const first = streams[0];
    const hello = events().filter((block) => block.includes('event: hello'))[0] ?? '';
    first?.send(hello);

    // Fire says a new status, and then — to the stream that is open — that the instance stopped.
    first?.send(`event: status\ndata: ${JSON.stringify(recorded<Status>(SERVED, 'status-stopped'))}`);
    await new Promise((resolve) => setTimeout(resolve, 0));
    first?.send(`event: services\ndata: ${JSON.stringify(recorded<Services>(SERVED, 'services-stopped'))}`);

    await settled(() => expect(all(root, '[data-offer="start"]')).toHaveLength(1));
    expect(streams).toHaveLength(1);
  });
});
