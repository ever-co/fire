// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The setup view of M5, whole (spec F13, D-F13-34, A-F13-23): the step the server's words open,
// the timeline a person reads any step from, what the page reads and when, and the page's outline.
//
// Until the recordings of a whole setup exist, these read the sets M2 to M4 recorded
// from a real `fire serve`, which hold no `Status.setup`: a server without a `Host`, whose page
// shows where the setup stands and offers no command. They are the M2 tests of the whole page,
// carried to the steps.

import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import type { Ranking } from '../shared/api/fire-v1.gen';
import { all, draw, read } from '../test/dom';
import { document as recorded, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { SetupView } from './SetupView';

const heading = (root: HTMLElement): string => read(root.querySelector('#step-heading'));
const stepTitle = (n: number, name: string): string => words.steps.numbered({ n: String(n), name });

async function page(fetch: Fetch): Promise<HTMLElement> {
  const root = draw(() => <SetupView fetch={fetch} />);
  await settled(() => expect(root.querySelector('#step-heading')).not.toBeNull());
  await settled(() => expect(read(root.querySelector('main'))).not.toContain('Reading…'));
  return root;
}

/** A stream of the given events after `hello`, as Fire sends one. */
function streamOf(...frames: { event: string; data: unknown }[]): Response {
  const hello = 'event: hello\ndata: {"api_version":"v1","heartbeat_s":15,"lifetime_s":900}\n\n';
  const body = hello + frames.map((frame) => `event: ${frame.event}\ndata: ${JSON.stringify(frame.data)}\n\n`).join('');
  return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } });
}

describe('the step that is open', () => {
  it.each([
    ['edge-empty', 1, 'welcome'],
    ['beta-empty', 1, 'welcome'],
    ['edge-synced', 4, 'machine'],
    ['edge-planned', 5, 'what-for']
  ] as const)('over %s is step %i, the one the table gives for the server\'s words', async (set, n, step) => {
    const root = await page(replay(set));
    expect(heading(root)).toBe(stepTitle(n, words.steps.names[step]));
    const current = root.querySelector('nav [aria-current="step"]');
    expect(read(current)).toContain(words.steps.names[step]);
    expect(read(current)).toContain(words.steps.current);
    // Every step before it is done, every one after it to come, in words.
    const where = all(root, 'nav .step-where').map((element) => read(element));
    expect(where.slice(0, n - 1).every((word) => word === words.steps.done)).toBe(true);
    expect(where.slice(n).every((word) => word === words.steps.toCome)).toBe(true);
  });

  it('offers no command on a server that takes none: no Start, no Plan, no choice of brain', async () => {
    const root = await page(replay('edge-empty'));
    expect(read(root.querySelector('main'))).toContain('`fire setup` starts it in a terminal.'.replace(/`/g, ''));
    expect(all(root, 'main button').map((button) => read(button))).not.toContain(words.welcome.start);
    const planned = await page(replay('edge-planned'));
    expect(all(planned, 'main button').map((button) => read(button))).not.toContain(words.whatFor.plan);
  });
});

describe('the timeline', () => {
  it('shows any step a person opens, moves focus to its heading, and goes back to where the setup is', async () => {
    const root = await page(replay('edge-planned'));
    const brain = all(root, 'nav button').find((button) => read(button).includes(words.steps.names.brain)) as HTMLButtonElement;
    brain.click();
    await settled(() => expect(heading(root)).toBe(stepTitle(3, words.steps.names.brain)));
    await settled(() => expect(document.activeElement?.id).toBe('step-heading'));
    expect(brain.getAttribute('aria-pressed')).toBe('true');
    // The setup is still where it was, and says so.
    expect(read(root.querySelector('nav [aria-current="step"]'))).toContain(words.steps.names['what-for']);
    expect(read(root.querySelector('main'))).toContain(words.page.reading);
    await settled(() => expect(read(root.querySelector('#brains'))).toContain('Qwen3.5 4B on this machine'));
    (all(root, 'main button').find((button) => read(button) === words.page.backTo({ name: words.steps.names['what-for'] })) as HTMLButtonElement).click();
    await settled(() => expect(heading(root)).toBe(stepTitle(5, words.steps.names['what-for'])));
  });

  it("says what a step that is done holds, in the documents' words", async () => {
    const root = await page(replay('edge-planned'));
    const done = read(root.querySelector('nav [data-step="knowledge"]'));
    const kb = recorded<{ release: number }>('edge-planned', 'kb');
    expect(done).toContain(words.steps.release({ n: String(kb.release) }));
    expect(read(root.querySelector('nav [data-step="brain"]'))).toContain('none');
  });
});

describe('what the page reads', () => {
  it('reads status first, then each document from its own route, and asks for nothing else', async () => {
    const seen: string[] = [];
    const root = await page(replay('edge-planned', seen));
    await settled(() => expect(seen).toContain('/fire/v1/events'));
    expect(seen[0]).toBe('/fire/v1/status');
    expect([...new Set(seen)].sort()).toEqual(
      [
        '/fire/v1/active',
        '/fire/v1/brain',
        '/fire/v1/catalog',
        '/fire/v1/events',
        '/fire/v1/kb',
        '/fire/v1/machine',
        '/fire/v1/machine/class',
        '/fire/v1/services',
        '/fire/v1/status'
      ].sort()
    );
    expect(read(root.querySelector('aside'))).toMatch(/The stream is open\.|The stream ended\./);
  });

  it('asks the judged catalogue for the intent a person picks, and draws the ranking', async () => {
    const seen: string[] = [];
    const root = await page(replay('edge-planned', seen));
    (root.querySelector('#what-for input[name="intent"][value="balanced"]') as HTMLInputElement).click();
    const ranking = recorded<Ranking>('edge-planned', 'judged-balanced');
    await settled(() => expect(read(root.querySelector('#what-for'))).toContain(words.judged.ranked({ n: String(ranking.ranked.length) })));
    expect(seen).toContain('/fire/v1/catalog/models?slot=text&intent=balanced');
    expect(read(root.querySelector('#what-for'))).toContain(`${words.whatFor.slot} text`);
  });

  it('reads everything again when asked', async () => {
    const seen: string[] = [];
    const root = await page(replay('edge-synced', seen));
    const before = seen.filter((path) => path === '/fire/v1/status').length;
    (root.querySelector('header button') as HTMLButtonElement).click();
    await settled(() => expect(seen.filter((path) => path === '/fire/v1/status').length).toBe(before + 1));
    expect(read(root.querySelector('header'))).toContain(words.lastRead);
  });

  it('draws what the new reading says, not what the old one said: a profile saved opens the next step', async () => {
    // The knowledge base synced and no profile saved, then, after commands in another terminal, one saved.
    let set = 'edge-synced';
    const fetch: Fetch = (input, init) => replay(set)(input, init);
    const root = await page(fetch);
    expect(heading(root)).toBe(stepTitle(4, words.steps.names.machine));
    expect(read(root.querySelector('main'))).toContain(words.machineCard.quickLook);
    set = 'edge-planned';
    (root.querySelector('header button') as HTMLButtonElement).click();
    await settled(() => expect(heading(root)).toBe(stepTitle(5, words.steps.names['what-for'])));
  });

  it('reads status again on a setup event, and everything again when an operation ends', async () => {
    const seen: string[] = [];
    const recordedSet = replay('edge-synced', seen);
    const fetch: Fetch = (input, init) => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
      if (path !== '/fire/v1/events') return recordedSet(input, init);
      seen.push(path);
      return Promise.resolve(
        streamOf(
          { event: 'setup', data: { offers: [] } },
          { event: 'operation', data: { op_id: 'op_01M7GRTF7HQN2S8PFBCACN05YB', kind: 'kb_sync', state: 'running', started: '2026-11-16T10:00:00Z' } },
          { event: 'operation', data: { op_id: 'op_01M7GRTF7HQN2S8PFBCACN05YB', kind: 'kb_sync', state: 'succeeded', started: '2026-11-16T10:00:00Z' } }
        )
      );
    };
    const root = await page(fetch);
    // Once when the page opened, once for `setup`, once for the operation in hand, and once when it ended.
    await settled(() => expect(seen.filter((path) => path === '/fire/v1/status').length).toBe(4));
    // Only the end of the operation reads the other documents again.
    await settled(() => expect(seen.filter((path) => path === '/fire/v1/kb').length).toBe(2));
    expect(root.querySelector('#step-heading')).not.toBeNull();
  });
});

describe('"Start" on a new root (D-F13-35, A-F13-24)', () => {
  it('sends the sync, follows it to its end on the stream, and then sends the measurement, each once', async () => {
    const empty = recorded<Record<string, unknown> & { api_features: string[] }>('edge-empty', 'status');
    let phase: 'new' | 'syncing' | 'synced' = 'new';
    const operation = (state: string, id = 'op_01M7GRTF7HQN2S8PFBCACN05YB'): Record<string, unknown> => ({ op_id: id, kind: 'kb_sync', state, started: '2026-11-16T10:00:00Z' });
    const status = (): Record<string, unknown> => ({
      ...empty,
      api_features: [...empty.api_features, 'kb_sync', 'profile_save'],
      setup: { offers: [] },
      // Before the press, the last operation that ended is an older sync: it is not the one the press asks for.
      operation: phase === 'new' ? operation('succeeded', 'op_01M7GRTF7HQN2S8PFBCACN05YA') : operation(phase === 'syncing' ? 'running' : 'succeeded')
    });
    const sent: string[] = [];
    let push: (text: string) => void = () => undefined;
    const events = new ReadableStream<Uint8Array>({
      start(controller) {
        const encoder = new TextEncoder();
        push = (text) => controller.enqueue(encoder.encode(text));
        push('event: hello\ndata: {"api_version":"v1","heartbeat_s":15,"lifetime_s":900}\n\n');
      }
    });
    const json = (body: unknown, code = 200): Response => new Response(JSON.stringify(body), { status: code, headers: { 'content-type': 'application/json' } });
    const fetch: Fetch = (input, init) => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
      if (init?.method === 'POST') {
        sent.push(path);
        if (path === '/fire/v1/kb/sync') phase = 'syncing';
        return Promise.resolve(json(operation('running'), 202));
      }
      if (path === '/fire/v1/events') return Promise.resolve(new Response(events, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
      if (path === '/fire/v1/status') return Promise.resolve(json(status()));
      return replay(phase === 'synced' ? 'edge-synced' : 'edge-empty')(input, init);
    };
    const root = await page(fetch);
    expect(heading(root)).toBe(stepTitle(1, words.steps.names.welcome));
    (all(root, 'main button').find((one) => read(one) === words.welcome.start) as HTMLButtonElement).click();
    await settled(() => expect(sent).toEqual(['/fire/v1/kb/sync']));
    // The sync in hand opens the knowledge base's step.
    await settled(() => expect(heading(root)).toBe(stepTitle(2, words.steps.names.knowledge)));
    phase = 'synced';
    push(`event: operation\ndata: ${JSON.stringify(operation('succeeded'))}\n\n`);
    await settled(() => expect(sent).toEqual(['/fire/v1/kb/sync', '/fire/v1/machine/profile']));
  });
});

describe('the page when Fire does not answer', () => {
  it("says so on the canvas, in the forwarder's words, and the stream tries again", async () => {
    const stopped: Fetch = () => Promise.resolve(response('edge-stopped', 'status'));
    const root = await page(stopped);
    const text = read(root.querySelector('main'));
    expect(text).toContain('Fire is not answering.');
    expect(text).toContain('The development forwarder says: Fire is not answering on this machine. fire serve starts it.');
    await settled(() => expect(read(root.querySelector('aside'))).toContain('The page tries again in'));
  });

  it('shows the empty states of a new state root on the steps a person opens', async () => {
    const root = await page(replay('edge-empty'));
    const open = async (step: keyof typeof words.steps.names): Promise<string> => {
      (all(root, 'nav button').find((button) => read(button).includes(words.steps.names[step])) as HTMLButtonElement).click();
      await settled(() => expect(heading(root)).toContain(words.steps.names[step]));
      return read(root.querySelector('main'));
    };
    expect(await open('knowledge')).toContain(words.knowledge.empty);
    expect(await open('brain')).toContain(words.brains.empty);
    // The machine is there all the same: one document's answer never blanks another.
    expect(await open('machine')).toContain(words.machine.memoryTotal);
  });
});

describe('the outline of the page', () => {
  it.each(['edge-empty', 'edge-planned'])('over %s: landmarks, headings in order, every control named and labelled', async (set) => {
    const root = await page(replay(set));
    expect(all(root, 'h1').length).toBe(1);
    expect(all(root, 'header, nav, main, aside, footer').map((element) => element.tagName)).toEqual(['HEADER', 'NAV', 'MAIN', 'ASIDE', 'FOOTER']);
    expect(root.querySelector('nav')?.getAttribute('aria-label')).toBe(words.steps.label);
    expect(root.querySelector('main')?.getAttribute('aria-labelledby')).toBe('step-heading');
    const levels = all(root, 'h1, h2, h3, h4, h5, h6').map((element) => Number(element.tagName.slice(1)));
    for (let index = 1; index < levels.length; index += 1) {
      expect((levels[index] ?? 0) - (levels[index - 1] ?? 0), `heading ${String(index)}`).toBeLessThanOrEqual(1);
    }
    // Nothing leaves the page: no image, no frame, no form to send, and no link but the one to the
    // step shown (D-F13-89), whose target is on the page.
    expect(all(root, 'img, iframe, form, script, link')).toEqual([]);
    expect(all(root, 'a').map((link) => link.getAttribute('href'))).toEqual(['#step-heading']);
    expect(root.querySelector('#step-heading')).not.toBeNull();
    for (const input of all(root, 'input, select')) {
      const labelled = input.closest('label') ?? root.querySelector(`label[for="${input.id}"]`);
      expect(labelled, input.outerHTML).not.toBeNull();
    }
    for (const button of all(root, 'button')) expect(read(button).length).toBeGreaterThan(0);
    expect(all(root, '[tabindex]').every((element) => Number(element.getAttribute('tabindex')) <= 0)).toBe(true);
  });
});
