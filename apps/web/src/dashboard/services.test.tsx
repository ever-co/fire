// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// An instance's log stays open while Fire's events draw the list again (spec F14, D-F14-12, D-F14-40).
// The browser suite found the log a person had opened closed by the next `services` event — the
// instance becoming ready after a start — and never shown (F20's journey, at 1470 pixels).

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { board as words } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import { all, draw } from '../test/dom';
import { folder, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { Dashboard } from './Dashboard';

const SET = 'dash-served';

/** The events of the set's recorded stream with this name, as the server sent them, in order. */
const recordedEvents = (name: string): string[] =>
  readFileSync(`${folder(SET)}events.txt`, 'utf8')
    .split('\n\n')
    .filter((block) => block.split('\n').includes(`event: ${name}`));

/** `dash-served`'s documents once the instance serves, with the stream played by the test. */
function served(): { fetch: Fetch; asked: string[]; play: (block: string) => void } {
  const plain = replay(SET);
  const asked: string[] = [];
  const encoder = new TextEncoder();
  let play: (block: string) => void = () => undefined;
  const named: Readonly<Record<string, string>> = {
    '/fire/v1/status': 'status',
    '/fire/v1/services': 'services',
    '/fire/v1/residency': 'residency'
  };
  const fetch: Fetch = (input, init) => {
    const url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url, 'http://127.0.0.1');
    asked.push(url.pathname);
    if (url.pathname === '/fire/v1/events') {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          play = (block) => controller.enqueue(encoder.encode(`${block}\n\n`));
          // A stream opens with the server's `hello`, as every recorded stream does.
          for (const hello of recordedEvents('hello')) play(hello);
        }
      });
      return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    }
    if (url.pathname.endsWith('/logs')) return Promise.resolve(response(SET, 'logs-1'));
    const name = named[url.pathname];
    if (name !== undefined) return Promise.resolve(response(SET, name));
    return plain(input, init);
  };
  return { fetch, asked, play: (block) => play(block) };
}

const button = (root: HTMLElement, name: string): HTMLButtonElement | undefined =>
  all(root, 'main button').find((one) => one.textContent === name) as HTMLButtonElement | undefined;

const logReads = (asked: string[]): number => asked.filter((path) => path.endsWith('/logs')).length;

describe('an instance’s log (D-F14-12, D-F14-40)', () => {
  it('stays open, and is read again, when an event draws the list anew; closed, it stays closed', async () => {
    const { fetch, asked, play } = served();
    const root = draw(() => <Dashboard fetch={fetch} page="services" onSetup={() => undefined} />);
    await settled(() => expect(asked).toContain('/fire/v1/events'));
    const show = await settled(() => {
      const found = button(root, words.services.showLog);
      expect(found).toBeDefined();
      return found as HTMLButtonElement;
    });
    show.click();
    await settled(() => expect(root.querySelector('main pre.log')?.textContent).toContain('standin: listening'));
    const read = logReads(asked);

    // Fire says the instances changed: the same instance, in a new document, as the recorded `services` event carries it.
    const changes = recordedEvents('services');
    expect(changes.length).toBeGreaterThan(1);
    play(changes.at(-1) ?? '');
    await settled(() => expect(logReads(asked)).toBeGreaterThan(read));
    await settled(() => expect(root.querySelector('main pre.log')?.textContent).toContain('standin: listening'));
    const hide = button(root, words.services.hideLog);
    expect(hide?.getAttribute('aria-expanded')).toBe('true');

    // Closed by the person, it stays closed when the list is drawn again, and nothing is read for it.
    hide?.click();
    await settled(() => expect(root.querySelector('main pre.log')).toBeNull());
    const closed = logReads(asked);
    play(changes.at(-2) ?? '');
    await settled(() => expect(button(root, words.services.showLog)?.getAttribute('aria-expanded')).toBe('false'));
    expect(root.querySelector('main pre.log')).toBeNull();
    expect(logReads(asked)).toBe(closed);
  });

  it('is read again at a `service_state` event alone, with no `services` event after it', async () => {
    const { fetch, asked, play } = served();
    const root = draw(() => <Dashboard fetch={fetch} page="services" onSetup={() => undefined} />);
    await settled(() => expect(asked).toContain('/fire/v1/events'));
    const show = await settled(() => {
      const found = button(root, words.services.showLog);
      expect(found).toBeDefined();
      return found as HTMLButtonElement;
    });
    show.click();
    await settled(() => expect(root.querySelector('main pre.log')).not.toBeNull());
    const read = logReads(asked);

    // The instance's state changed, and the server said only that: its log may hold new lines.
    const states = recordedEvents('service_state');
    expect(states.length).toBeGreaterThan(0);
    play(states.at(-1) ?? '');
    await settled(() => expect(logReads(asked)).toBeGreaterThan(read));
    expect(button(root, words.services.hideLog)?.getAttribute('aria-expanded')).toBe('true');
    await settled(() => expect(root.querySelector('main pre.log')?.textContent).toContain('standin: listening'));
  });
});
