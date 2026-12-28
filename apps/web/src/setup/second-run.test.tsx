// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// What the M5 exit demo's second run found in the view (spec F13, D-F13-93 … D-F13-95, A-F13-35),
// over the documents and the stream `setup-elevated` recorded from a real `fire serve`.
//
// The first finding is the page's whole, so it is proved over the setup view with a stand-in Fire whose
// documents move from the restart to `DONE` underneath the page while the recorded stream says so —
// the way the run went in the demo, carried on after the last command — and nobody presses anything.

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { Fetch, Outcome } from '../shared/api/client';
import type { Plan, Review, RunBench, RunJournal, RunRecord, Status } from '../shared/api/fire-v1.gen';
import { meaning } from '../shared/ui/pieces';
import { all, draw, read } from '../test/dom';
import { document as recorded, folder } from '../test/recordings';
import { settled } from '../test/wait';
import { consentsOf, ReviewCard } from './cards/Review';
import { FireProvider, type Fire } from './fire';
import { MeasuredSection } from './sections/Measured';
import { SetupView } from './SetupView';

const SET = 'setup-elevated';
/** The run the set carries out, as its own record names it. */
const RUN = recorded<RunRecord>(SET, 'run-2').run_id;

/** The recorded stream, block by block, each as the server wrote it. */
const blocks: string[] = readFileSync(`${folder(SET)}events.txt`, 'utf8')
  .split(/\r?\n\r?\n+/)
  .filter((block) => block.trim() !== '');
const at = (pattern: string): number => {
  const found = blocks.findIndex((block) => block.includes(pattern));
  if (found < 0) throw new Error(`the stream of ${SET} holds no block with ${pattern}`);
  return found;
};
const HELLO = blocks[at('event: hello')] as string;
/** From the run carried on after the restart to the line that says it is done. */
const afterBoot = at('"from":"WAITING_REBOOT","state":"EXECUTE"');
const done = at('"from":"PUBLISH","state":"DONE"');
const carried = blocks.slice(afterBoot, done);
const toDone = blocks.slice(afterBoot, done + 1);
/** The server's `setup` words after it put the run down (F12 D-F12-64, D-F12-68). */
const wordsAfter = blocks.slice(done + 1).filter((block) => /^event: setup$/m.test(block));

/**
 * What the server serves as the run goes on: `waiting` after the restart, before "Carry on" was
 * answered; `stopped` once the run is `DONE` and before the server started what it set up — the
 * engines are stopped while a run is carried (F12 D-F12-68), so the endpoint has no model and no
 * engine runs; `done` once they are started. Every document is the set's own; `stopped`'s status is
 * the recorded `DONE` status with the endpoint of a server whose engines are stopped, which is what
 * the status after the restart states.
 */
type Phase = 'waiting' | 'stopped' | 'done';

const stoppedStatus = (): string => {
  const status = recorded<Status>(SET, 'status-done');
  const restarted = recorded<Status>(SET, 'status-restarted');
  return JSON.stringify({ ...status, state: restarted.state, endpoint: restarted.endpoint });
};

function server(): {
  fetch: Fetch;
  phase: (now: Phase) => void;
  feed: (sent: string[]) => void;
  endStream: () => void;
  reads: string[];
  posts: string[];
} {
  let phase: Phase = 'waiting';
  const reads: string[] = [];
  const posts: string[] = [];
  const streams: ReadableStreamDefaultController<Uint8Array>[] = [];
  const encoder = new TextEncoder();
  const notFound = 'load.active';
  const named = (path: string): string | undefined => {
    const run = `/fire/v1/runs/${RUN}`;
    const before = phase === 'waiting';
    const table: Record<string, string> = {
      '/fire/v1/status': phase === 'waiting' ? 'status-restarted' : phase === 'stopped' ? 'stopped' : 'status-done',
      '/fire/v1/kb': 'load.kb',
      '/fire/v1/brain': 'load.brain',
      '/fire/v1/machine': 'load.machine',
      '/fire/v1/catalog': 'load.catalog',
      '/fire/v1/machine/class': 'load.machine-class',
      '/fire/v1/workloads': 'load.workloads',
      '/fire/v1/keys': 'load.keys',
      '/fire/v1/undo': 'load.undo',
      '/fire/v1/machine/calibration': 'calibration',
      '/fire/v1/services': phase === 'done' ? 'services' : 'load.services',
      '/fire/v1/active': before ? notFound : 'active',
      [run]: before ? 'run-2-same-boot' : 'run-2-done',
      [`${run}/plan`]: 'run-2-done.plan',
      [`${run}/review`]: before ? 'run-2.review' : 'run-2-done.review',
      [`${run}/journal`]: before ? 'run-2.journal' : 'run-2-done.journal',
      [`${run}/bench`]: before ? notFound : 'run-2.bench',
      [`${run}/tuning`]: before ? notFound : 'run-2.tuning'
    };
    return table[path];
  };
  const fetch: Fetch = (input, init) => {
    const path = (typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url).split('?')[0] ?? '';
    if (init?.method === 'POST') {
      posts.push(path);
      return Promise.reject(new Error(`nobody pressed anything, and ${path} was sent`));
    }
    reads.push(path);
    if (path === '/fire/v1/events') {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          streams.push(controller);
          controller.enqueue(encoder.encode(`${HELLO}\n\n`));
        }
      });
      return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    }
    const name = named(path);
    if (name === undefined) return Promise.resolve(new Response('{}', { status: 404, headers: { 'content-type': 'application/json' } }));
    const body = name === 'stopped' ? stoppedStatus() : readFileSync(`${folder(SET)}${name}.json`);
    const status = name === notFound || name === 'calibration' ? 404 : 200;
    return Promise.resolve(new Response(body, { status, headers: { 'content-type': 'application/json; charset=utf-8' } }));
  };
  return {
    fetch,
    phase: (now) => {
      phase = now;
    },
    feed: (sent) => streams.at(-1)?.enqueue(encoder.encode(`${sent.join('\n\n')}\n\n`)),
    endStream: () => {
      const stream = streams.at(-1);
      stream?.enqueue(encoder.encode(': lifetime reached\n\n'));
      stream?.close();
    },
    reads,
    posts
  };
}

const heading = (root: HTMLElement): string => read(root.querySelector('#step-heading'));
const numbered = (n: string, name: keyof typeof words.steps.names): string => words.steps.numbered({ n, name: words.steps.names[name] });
const count = (reads: string[], path: string): number => reads.filter((one) => one === path).length;
const endpoint = recorded<Status>(SET, 'status-done').endpoint;
const command = endpoint?.examples?.[0]?.command ?? '';
const model = endpoint?.models[0]?.model ?? '';

/** The page over the stand-in, settled at step 7 after the restart, with the stream open. */
async function afterTheRestart(): Promise<{ root: HTMLElement; fire: ReturnType<typeof server> }> {
  const fire = server();
  const root = draw(() => <SetupView fetch={fire.fetch} />);
  await settled(() => expect(heading(root)).toBe(numbered('7', 'setting-up')));
  await settled(() => expect(fire.reads).toContain('/fire/v1/events'));
  return { root, fire };
}

const openStep8 = (root: HTMLElement): void => (root.querySelector('nav [data-step="measured"] button') as HTMLButtonElement).click();

describe('what is set up, read again when the setup run is put down (D-F13-93, finding 17)', () => {
  it('reads the checkpoint reason on the closing setup event even if the run never left REVIEW', async () => {
    const fire = server();
    let returned = false;
    const fetch: Fetch = async (input, init) => {
      const path = String(input);
      const response = await fire.fetch(input, init);
      if (!path.endsWith(`/runs/${RUN}`) && !path.endsWith('/journal')) return response;
      const document = await response.json();
      if (path.endsWith('/journal')) {
        if (returned) document.records.push({
          kind: 'note', state: 'REVIEW', run_id: RUN, seq: ++document.total, at: '2026-11-16T10:00:00Z',
          outputs: { code: 'reestimate', within: false }, message: 'The estimated speed fell.'
        });
      } else document.state = 'REVIEW';
      return Response.json(document);
    };
    const root = draw(() => <SetupView fetch={fetch} />);
    await settled(() => expect(heading(root)).toBe(numbered('6', 'review')));
    await settled(() => expect(read(root)).toContain(words.reviewCard.intro));
    expect(read(root)).not.toContain(words.reviewCard.changedEstimate);
    returned = true;
    fire.feed(wordsAfter);
    await settled(() => expect(read(root)).toContain('The estimated speed fell.'));
    expect(fire.posts).toHaveLength(0);
  });

  it('reads everything again when the run enters DONE: Ready shows the command, step 8 the engine, and nobody pressed a thing', async () => {
    expect(command).toContain('<key>');
    const { root, fire } = await afterTheRestart();
    fire.phase('done');
    fire.feed(toDone);
    await settled(() => expect(heading(root)).toBe(numbered('9', 'ready')));
    await settled(() => expect(read(root.querySelector('main'))).toContain(command));
    expect(read(root.querySelector('main'))).not.toContain(words.readyCard.noCommands);
    openStep8(root);
    await settled(() => expect(heading(root)).toBe(numbered('8', 'measured')));
    const serving = read(root.querySelector('main .services'));
    expect(serving).toContain(`${model} — ready`);
    expect(read(root.querySelector('main .active'))).toContain(`text: ${model} — ${words.measured.resident}`);
    expect(read(root.querySelector('main'))).not.toContain(words.measured.noServices);
    expect(read(root.querySelector('main'))).not.toContain(words.measured.nothingActive);
    expect(fire.posts).toEqual([]);
  });

  it("reads everything again at the server's setup words after DONE, which come once it started what the run set up", async () => {
    const { root, fire } = await afterTheRestart();
    // The run is done; the server has not yet started the engine it set up.
    fire.phase('stopped');
    fire.feed(toDone);
    await settled(() => expect(heading(root)).toBe(numbered('9', 'ready')));
    await settled(() => expect(read(root.querySelector('main'))).toContain(words.readyCard.noCommands));
    openStep8(root);
    await settled(() => expect(read(root.querySelector('main'))).toContain(words.measured.noServices));
    // It has, and says what the setup may do now.
    expect(wordsAfter.length).toBeGreaterThan(0);
    fire.phase('done');
    fire.feed(wordsAfter.slice(0, 1));
    await settled(() => expect(read(root.querySelector('main .services'))).toContain(`${model} — ready`));
    expect(read(root.querySelector('main'))).not.toContain(words.measured.noServices);
    (root.querySelector('nav [data-step="ready"] button') as HTMLButtonElement).click();
    await settled(() => expect(read(root.querySelector('main'))).toContain(command));
    expect(fire.posts).toEqual([]);
  });

  it('reads nothing but the run while it is carried: progress, actions and the states it passes through', async () => {
    const { root, fire } = await afterTheRestart();
    await settled(() => expect(count(fire.reads, '/fire/v1/services')).toBeGreaterThan(0));
    const services = count(fire.reads, '/fire/v1/services');
    const statuses = count(fire.reads, '/fire/v1/status');
    const runs = count(fire.reads, `/fire/v1/runs/${RUN}`);
    expect(carried.some((block) => /^event: progress$/m.test(block))).toBe(true);
    fire.feed(carried);
    await settled(() => expect(count(fire.reads, `/fire/v1/runs/${RUN}`)).toBeGreaterThan(runs));
    await settled(() => expect(read(root.querySelector('.run-events'))).toContain('PUBLISH'));
    expect(count(fire.reads, '/fire/v1/services')).toBe(services);
    expect(count(fire.reads, '/fire/v1/status')).toBe(statuses);
  });

  it('reads everything again when the stream opens again after its lifetime', async () => {
    const { fire } = await afterTheRestart();
    await settled(() => expect(count(fire.reads, '/fire/v1/services')).toBeGreaterThan(0));
    const services = count(fire.reads, '/fire/v1/services');
    fire.endStream();
    await settled(() => expect(count(fire.reads, '/fire/v1/events')).toBe(2));
    await settled(() => expect(count(fire.reads, '/fire/v1/services')).toBe(services + 1));
  });
});

describe('a missing figure says why (D-F13-94, finding 18)', () => {
  // The benchmark of `m5-rerun`: recorded when the stand-in engine answered three tokens at once, so its test of
  // generation has no figure and says `TOO_SHORT`. The sets recorded since have the stand-in generating, and a figure.
  const bench = recorded<RunBench>('m5-rerun', 'load.run.bench');
  const section = (): HTMLElement =>
    draw(() => (
      <MeasuredSection
        served={true}
        runOpen={true}
        servesServing={false}
        tuning={undefined}
        bench={{ kind: 'document', document: bench }}
        services={undefined}
        active={undefined}
      />
    ));
  const sentence = (name: 'Absent' | 'TestKind', word: string): string => (meaning(name, word) ?? '').replace(/\s+/g, ' ').trim();

  it('names the absent code beside the missing generation figure', () => {
    const tg = bench.records[0]?.tests.find((test) => test.test === 'tg');
    expect(tg?.absent).toBe('TOO_SHORT');
    const cells = all(section(), 'table.bench tbody td').map(read);
    expect(cells[1]).toBe(`${words.measured.noFigure} (TOO_SHORT)`);
  });

  it("lists every test the record says is absent, each with the vocabulary's sentence for its kind and its code", () => {
    const root = section();
    expect(read(root)).toContain(words.measured.absentIntro);
    const absent = bench.records.flatMap((record) => record.tests.filter((test) => test.absent !== undefined && test.absent !== null));
    expect(absent.map((test) => test.test).sort()).toEqual(['load', 'tg']);
    for (const test of absent) {
      const item = read(root.querySelector(`.absent li[data-test="${test.test}"]`));
      expect(item).toContain(`${test.test} — ${sentence('TestKind', test.test)}`);
      expect(item).toContain(`${String(test.absent)} — ${sentence('Absent', String(test.absent))}`);
    }
    // A test with a figure is not listed.
    expect(root.querySelector('.absent li[data-test="pp"]')).toBeNull();
    expect(root.querySelector('.absent li[data-test="ttft"]')).toBeNull();
  });

  it('says nothing more where every test has a figure', () => {
    const measured: RunBench = { ...bench, records: bench.records.map((record) => ({ ...record, tests: record.tests.map((test) => ({ ...test, absent: null })) })) };
    const root = draw(() => (
      <MeasuredSection served={true} runOpen={true} servesServing={false} tuning={undefined} bench={{ kind: 'document', document: measured }} services={undefined} active={undefined} />
    ));
    expect(root.querySelector('.absent')).toBeNull();
    expect(read(root)).not.toContain(words.measured.absentIntro);
  });
});

describe('"Approve…" says what it waits for (D-F13-95, finding 19)', () => {
  const review = recorded<Review>(SET, 'run-2.review');
  const plan = recorded<Plan>(SET, 'run-2.plan');
  const fire: Fire = {
    read: () => Promise.resolve({ kind: 'unexpected', status: 404 } as never),
    send: () => Promise.resolve({ kind: 'document', document: {} } as Outcome<unknown> as never),
    serves: (feature) => ['runs_write'].includes(feature),
    reading: () => 1
  };
  const card = (): HTMLElement =>
    draw(() => (
      <FireProvider value={fire}>
        <ReviewCard
          review={{ kind: 'document', document: review }}
          plan={{ kind: 'document', document: plan }}
          run={recorded<RunRecord>(SET, 'run-2')}
          journal={{ kind: 'document', document: recorded<RunJournal>(SET, 'run-2.journal') }}
          setup={{ run_id: RUN, waiting: 'approval', offers: ['plan', 'pick', 'approve'] }}
          intent={undefined}
          workload={undefined}
          model={undefined}
        />
      </FireProvider>
    ));

  it('names the consents still to be ticked beside the disabled button, as its description, and goes once they are ticked', () => {
    const flags = consentsOf(review).map((need) => need.flag);
    expect(flags).toEqual(['large_download']);
    const root = card();
    const approve = all(root, 'form.approval button').find((button) => read(button) === words.reviewCard.approve) as HTMLButtonElement;
    expect(approve.disabled).toBe(true);
    const why = root.querySelector('#approve-waits');
    expect(approve.getAttribute('aria-describedby')).toBe('approve-waits');
    expect(read(why)).toContain('large_download');
    expect(read(why)).toBe(read(draw(() => <span>{words.reviewCard.tickFirst({ consents: 'large_download' })}</span>)));
    (root.querySelector('form.approval input[value="large_download"]') as HTMLInputElement).click();
    expect(approve.disabled).toBe(false);
    expect(root.querySelector('#approve-waits')).toBeNull();
    expect(approve.getAttribute('aria-describedby')).toBeNull();
  });
});
