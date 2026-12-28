// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// What the dashboard is refused (spec F14, D-F14-23, D-F14-9; F13 D-F13-17, D-F13-46), over what a
// real `fire serve` answered in `dash-refusals`: a write refused for `conflict`, `not_found` and
// `bad_request` is drawn in Fire's own sentence with its codes, beside the act, and nothing is drawn
// as done; a route no Fire serves is never sent by the page, and the forwarder's own refusal of it is
// its own words.

import { describe, expect, it } from 'vitest';

import { board, words } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import { all, draw, read } from '../test/dom';
import { document as recorded, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { Dashboard } from './Dashboard';

const SET = 'dash-refusals';

interface FireError {
  error: { code: string; exit_code: number; message: string; reason?: string };
}

/** The recorded Fire, each command answered by the refusal recorded for it. */
function refusingFire(answers: Record<string, string>): { fetch: Fetch; posted: string[] } {
  const posted: string[] = [];
  const plain = replay(SET);
  const fetch: Fetch = (input, init) => {
    const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
    if (init?.method === 'POST') {
      posted.push(path);
      const name = Object.entries(answers).find(([prefix]) => path.startsWith(prefix))?.[1];
      if (name === undefined) return Promise.reject(new Error(`no refusal recorded for POST ${path}`));
      return Promise.resolve(response(SET, name));
    }
    return plain(input, init);
  };
  return { fetch, posted };
}

const controls = (within: Element): HTMLButtonElement[] => (all(within, 'button') as HTMLButtonElement[]).filter((one) => one.closest('dialog') === null);
const confirmIn = (within: Element): void => {
  const dialog = within.querySelector('dialog');
  (all(dialog ?? within, 'button') as HTMLButtonElement[]).find((one) => one.dataset['act'] !== 'cancel')?.click();
};
const saysAll = (text: string, refusal: FireError): void => {
  // Fire's sentence, its inline code drawn as code (F13 D-F13-87): the words, without the marks.
  expect(text).toContain(refusal.error.message.replaceAll('`', ''));
  expect(text).toContain(refusal.error.code);
  expect(text).toContain(String(refusal.error.exit_code));
  if (refusal.error.reason !== undefined) expect(text).toContain(refusal.error.reason);
};

describe('a refused write is drawn in Fire’s words (D-F14-23)', () => {
  it('not_found: an engine instance stopped that Fire does not have', async () => {
    const { fetch, posted } = refusingFire({ '/fire/v1/services/': 'stop-unknown' });
    const root = draw(() => <Dashboard fetch={fetch} page="services" onSetup={() => undefined} />);
    await settled(() => expect(controls(root).some((one) => read(one) === board.acts.stop)).toBe(true));
    controls(root)
      .find((one) => read(one) === board.acts.stop)
      ?.click();
    confirmIn(root.querySelector('main') ?? root);
    await settled(() => expect(posted).toHaveLength(1));
    await settled(() => saysAll(read(root.querySelector('main')), recorded<FireError>(SET, 'stop-unknown')));
  });

  it('not_found with its cause: a model unloaded that is not set up', async () => {
    const { fetch, posted } = refusingFire({ '/fire/v1/models/': 'unload-unknown' });
    const root = draw(() => <Dashboard fetch={fetch} page="models" onSetup={() => undefined} />);
    await settled(() => expect(controls(root).some((one) => read(one) === board.acts.unload)).toBe(true));
    controls(root)
      .find((one) => read(one) === board.acts.unload)
      ?.click();
    confirmIn(root.querySelector('main') ?? root);
    await settled(() => expect(posted).toHaveLength(1));
    await settled(() => saysAll(read(root.querySelector('main')), recorded<FireError>(SET, 'unload-unknown')));
  });

  it('conflict: the knowledge base fetched while another operation runs', async () => {
    const { fetch, posted } = refusingFire({ '/fire/v1/kb/sync': 'kb-sync-again' });
    const root = draw(() => <Dashboard fetch={fetch} page="settings" onSetup={() => undefined} />);
    await settled(() => expect(controls(root).some((one) => read(one) === words.knowledgeCard.sync)).toBe(true));
    controls(root)
      .find((one) => read(one) === words.knowledgeCard.sync)
      ?.click();
    await settled(() => expect(posted).toEqual(['/fire/v1/kb/sync']));
    await settled(() => saysAll(read(root.querySelector('main')), recorded<FireError>(SET, 'kb-sync-again')));
  });

  it('bad_request: a setting Fire refuses is drawn as refused, and the setting stays as Fire states it', async () => {
    const { fetch, posted } = refusingFire({ '/fire/v1/settings': 'settings-empty' });
    const root = draw(() => <Dashboard fetch={fetch} page="connect" onSetup={() => undefined} />);
    const part = (): Element => root.querySelector('#connect-keyless') ?? root;
    await settled(() => expect(controls(part()).some((one) => read(one) === board.connect.turnOn)).toBe(true));
    controls(part())
      .find((one) => read(one) === board.connect.turnOn)
      ?.click();
    confirmIn(part());
    await settled(() => expect(posted).toEqual(['/fire/v1/settings']));
    await settled(() => saysAll(read(part()), recorded<FireError>(SET, 'settings-empty')));
    expect(read(part())).toContain(board.connect.keylessOff);
  });
});

describe('a route no Fire serves (D-F14-35)', () => {
  it('is never sent by the page; the forwarder refuses it in its own words', async () => {
    const { fetch, posted } = refusingFire({});
    const root = draw(() => <Dashboard fetch={fetch} page="benchmarks" onSetup={() => undefined} />);
    await settled(() => expect(read(root.querySelector('main'))).toContain(board.notServed.benchmarks_write));
    expect(posted).toEqual([]);
    const forwarder = recorded<{ forwarder: { reason: string; message: string } }>(SET, 'benchmark-start');
    expect(forwarder.forwarder.reason).toBe('METHOD_NOT_ALLOWED');
  });
});
