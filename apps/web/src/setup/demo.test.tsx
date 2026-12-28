// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// What the M5 exit demo found in the view (spec F13, D-F13-81 … D-F13-92, A-F13-34): each finding
// over the documents and the stream `setup-elevated` recorded from a real `fire serve`, drawn the
// way the page draws them, and — where the finding is the page's whole — over the setup view with a
// stand-in Fire answering with those documents.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { createSignal, type JSX } from 'solid-js';
import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { Fetch, Outcome } from '../shared/api/client';
import { asRunEvent, NOT_OF_A_SETUP } from '../shared/api/events';
import type { BrainList, Catalog, EndpointStatus, Plan, Review, RunEvent, RunJournal, RunRecord, SetupState, Status, Workloads } from '../shared/api/fire-v1.gen';
import type { StreamEvent } from '../shared/api/stream';
import { marksOf, Prose, Shown } from '../shared/ui/pieces';
import { all, draw, read } from '../test/dom';
import { document as recorded, folder } from '../test/recordings';
import { settled } from '../test/wait';
import { BrainCard } from './cards/Brain';
import { ReadyCard } from './cards/Ready';
import { ReviewCard } from './cards/Review';
import { pendingElevation, SettingUpCard } from './cards/SettingUp';
import { WhatForCard } from './cards/WhatFor';
import { FireProvider, type Fire } from './fire';
import { StreamSection } from './sections/Stream';
import { SetupView } from './SetupView';

const SET = 'setup-elevated';
const review = recorded<Review>(SET, 'run-2.review');
const plan = recorded<Plan>(SET, 'run-2.plan');
const approvedPlan = recorded<Plan>(SET, 'run-2-done.plan');
const run = recorded<RunRecord>(SET, 'run-2');
/** The run the set carries out, as its own record names it: a recording made again has another id. */
const RUN = run.run_id;
const journal = recorded<RunJournal>(SET, 'run-2.journal');

/** The stream `setup-elevated` recorded, event by event, as the page's reader hands it on. */
const stream: StreamEvent[] = readFileSync(`${folder(SET)}events.txt`, 'utf8')
  .split(/\n\n+/)
  .flatMap((block): StreamEvent[] => {
    const event = /^event: (.*)$/m.exec(block)?.[1];
    const data = /^data: (.*)$/m.exec(block)?.[1];
    return event === undefined || data === undefined ? [] : [{ event, id: /^id: (.*)$/m.exec(block)?.[1] ?? null, data }];
  });
const runEvents = stream.flatMap((event) => {
  const one = asRunEvent(event);
  return one !== undefined && one.run_id === RUN ? [one] : [];
});
/** The setup run's events up to and including the first that `until` holds for. */
const upTo = (until: (event: RunEvent) => boolean): RunEvent[] => runEvents.slice(0, runEvents.findIndex(until) + 1);
/** The stream up to and including the run event `until` holds for, as the page received it. */
const streamUpTo = (until: (event: RunEvent) => boolean): StreamEvent[] => {
  const last = upTo(until).at(-1);
  return stream.slice(0, stream.findIndex((event) => asRunEvent(event) === undefined ? false : JSON.stringify(asRunEvent(event)) === JSON.stringify(last)) + 1);
};

interface Sent {
  route: string;
  body: unknown;
}

function standIn(features: string[], answer: (route: string) => Outcome<unknown> = () => ({ kind: 'document', document: {} })): { fire: Fire; sent: Sent[]; asked: string[] } {
  const sent: Sent[] = [];
  const asked: string[] = [];
  const fire: Fire = {
    read: (route) => {
      asked.push(route);
      return Promise.resolve({ kind: 'unexpected', status: 404 } as never);
    },
    send: (route, _parameters, body) => {
      sent.push({ route, body });
      return Promise.resolve(answer(route) as never);
    },
    serves: (feature) => features.includes(feature),
    reading: () => 1
  };
  return { fire, sent, asked };
}
const inFire = (fire: Fire, view: () => JSX.Element): HTMLElement => draw(() => <FireProvider value={fire}>{view()}</FireProvider>);
const doc = <T,>(document: T): Outcome<T> => ({ kind: 'document', document });
const button = (root: ParentNode, label: string): HTMLButtonElement | undefined =>
  all(root, 'button').find((one) => read(one) === label || read(one).startsWith(`${label}:`)) as HTMLButtonElement | undefined;

describe('the review beside a server that carries runs (D-F13-81, finding 2)', () => {
  const card = (features: string[], offers: SetupState['offers'], shown: Plan): HTMLElement =>
    inFire(standIn(features).fire, () => (
      <ReviewCard
        review={doc(review)}
        plan={doc(shown)}
        run={run}
        journal={doc(journal)}
        setup={{ run_id: RUN, waiting: 'approval', offers }}
        intent={undefined}
        workload={undefined}
        model={undefined}
      />
    ));

  it("says none of M2's read-only sentences, and that the plan is not approved yet with the approval below", () => {
    const text = read(card(['runs_write'], ['plan', 'pick', 'approve'], plan));
    for (const sentence of [words.plan.notApproved, words.review.downloadsIntro, words.review.actionsIntro]) expect(text).not.toContain(sentence);
    expect(text).toContain(`${words.review.approval} ${words.plan.approveBelow}`);
    expect(text).toContain(words.review.downloadsIntroCarried);
    expect(text).toContain(words.review.actionsIntroCarried);
  });

  it("draws the plan's own approval once it has one, and only says \"not approved yet\" where approve is not offered", () => {
    const approved = read(card(['runs_write'], ['plan'], approvedPlan));
    expect(approved).toContain(`${words.review.approval} ${words.plan.approvedBy} user`);
    expect(approved).not.toContain(words.plan.notApprovedYet);
    expect(read(card(['runs_write'], ['plan'], plan))).toContain(`${words.review.approval} ${words.plan.notApprovedYet}`);
  });

  it('keeps M2\'s sentences beside a server that does not take runs', () => {
    const text = read(card([], [], plan));
    for (const sentence of [words.plan.notApproved, words.review.downloadsIntro, words.review.actionsIntro]) expect(text).toContain(sentence);
  });
});

describe('words about something under way (D-F13-82, finding 6)', () => {
  const elevation = upTo((event) => event.type === 'elevation_requested');
  const finished = upTo((event) => event.type === 'step_finished' && event.n === 3);

  it("holds the administrator's prompt from its request until its action's result, and only while the run carries actions", () => {
    expect(elevation.at(-1)).toMatchObject({ type: 'elevation_requested', n: 3, prompt: 'system' });
    expect(pendingElevation(elevation, 'EXECUTE')).toMatchObject({ n: 3 });
    expect(pendingElevation(finished, 'EXECUTE')).toBeUndefined();
    for (const state of ['WAITING_REBOOT', 'FAILED', 'DONE', 'CANCELLED']) expect(pendingElevation(elevation, state), state).toBeUndefined();
    // A prompt asked again after the first ended is a new one.
    const again: RunEvent = { ...(elevation.at(-1) as RunEvent), seq: 999 };
    expect(pendingElevation([...finished, again], 'EXECUTE')).toMatchObject({ seq: 999 });
  });

  it('draws the alert while the prompt is pending and drops it once action 3 ended, through WAITING_REBOOT and DONE', () => {
    const [state, setState] = createSignal('EXECUTE');
    const [events, setEvents] = createSignal(streamUpTo((event) => event.type === 'elevation_requested'));
    const root = inFire(standIn([]).fire, () => (
      <SettingUpCard run={{ ...run, state: state() } as RunRecord} review={review} setup={{ run_id: RUN, offers: [] }} events={events()} />
    ));
    const alert = (): string => read(root.querySelector('[data-kind="elevated"]'));
    expect(alert()).toContain(words.settingUp.elevation({ n: '3' }));
    setEvents(streamUpTo((event) => event.type === 'step_finished' && event.n === 3));
    expect(alert()).toBe('');
    setEvents(stream);
    for (const now of ['WAITING_REBOOT', 'FAILED', 'DONE']) {
      setState(now);
      expect(alert(), now).toBe('');
    }
  });

  it('says "carrying the run on" while the run is carried, that it still waits on the same boot, and nothing once it failed', async () => {
    const [state, setState] = createSignal('FAILED');
    const { fire } = standIn([], () => ({ kind: 'document', document: run }));
    const root = inFire(fire, () => <SettingUpCard run={{ ...run, state: state() } as RunRecord} review={review} setup={{ run_id: RUN, offers: ['resume', 'undo'] }} events={[]} />);
    button(root, words.settingUp.carryOn)?.click();
    setState('EXECUTE');
    await settled(() => expect(read(root)).toContain(words.settingUp.carryingOn));
    setState('FAILED');
    expect(read(root)).not.toContain(words.settingUp.carryingOn);
    setState('WAITING_REBOOT');
    expect(read(root)).toContain(words.settingUp.stillWaits);
  });
});

describe('step 5 before the machine is measured (D-F13-83, finding 5)', () => {
  const catalogue = recorded<Catalog>(SET, 'load.catalog');
  const workloads = recorded<Workloads>(SET, 'load.workloads');
  const card = (measured: boolean): { root: HTMLElement; sent: Sent[]; asked: string[] } => {
    const { fire, sent, asked } = standIn(['catalog_models', 'profile_save', 'workloads'], () => ({ kind: 'document', document: {} }));
    const root = inFire(fire, () => (
      <WhatForCard
        catalogue={doc(catalogue)}
        workloads={doc(workloads)}
        setup={{ offers: ['plan'] }}
        choices={{ intent: 'fastest', workload: undefined, model: undefined }}
        onChoices={() => undefined}
        device={undefined}
        runIntent={undefined}
        measured={measured}
        operation={undefined}
      />
    ));
    return { root, sent, asked };
  };

  it('asks for no ranking, says the machine has to be measured first, and measures when asked', async () => {
    const { root, sent, asked } = card(false);
    expect(read(root)).toContain(words.whatFor.measureFirst);
    expect(asked).toEqual([]);
    button(root, words.machineCard.measure)?.click();
    expect(sent).toEqual([{ route: '/fire/v1/machine/profile', body: null }]);
    // "Plan" stays: a plan measures first.
    expect(button(root, words.whatFor.plan)).toBeDefined();
  });

  it('asks for the ranking once the machine is measured', async () => {
    const { root, asked } = card(true);
    expect(read(root)).not.toContain(words.whatFor.measureFirst);
    await settled(() => expect(asked).toEqual(['/fire/v1/catalog/models']));
  });

  it('opens over the recorded set, whose class was worked out from a look just taken, with the measurement asked for first', async () => {
    expect(recorded<{ profile: object }>(SET, 'load.machine-class').profile).toHaveProperty('probed');
    const { fetch, seen } = elevated(() => 'status');
    const root = draw(() => <SetupView fetch={fetch} />);
    // Nobody chose a brain in this set (F12 D-F12-96), so the table opens step 3 before step 4, which a
    // class worked out from a look would open; the person opens step 5 to read it.
    await settled(() => expect(read(root.querySelector('#step-heading'))).toBe(words.steps.numbered({ n: '3', name: words.steps.names.brain })));
    await settled(() => expect(read(root.querySelector('main'))).not.toContain('Reading…'));
    (root.querySelector('nav [data-step="what-for"] button') as HTMLButtonElement).click();
    await settled(() => expect(read(root.querySelector('main'))).toContain(words.whatFor.measureFirst));
    (root.querySelector('#what-for input[name="intent"][value="fastest"]') as HTMLInputElement).click();
    expect(seen.filter((path) => path.startsWith('/fire/v1/catalog/models'))).toEqual([]);
  });
});

describe('copying (D-F13-84, finding 4)', () => {
  const endpoint = recorded<Status>(SET, 'status-done').endpoint as EndpointStatus;
  const withClipboard = (clipboard: unknown): void => {
    Object.defineProperty(navigator, 'clipboard', { value: clipboard, configurable: true });
  };

  it('says "Copied" when the clipboard took it', async () => {
    const written: string[] = [];
    withClipboard({ writeText: (text: string) => (written.push(text), Promise.resolve()) });
    const root = inFire(standIn([]).fire, () => <ReadyCard endpoint={endpoint} />);
    button(root, words.readyCard.copy)?.click();
    await settled(() => expect(read(root)).toContain(words.readyCard.copied));
    expect(written).toEqual([endpoint.examples?.[0]?.command]);
  });

  it('says that the browser refused, and leaves the command selected, when the clipboard refuses or is absent', async () => {
    for (const clipboard of [{ writeText: () => Promise.reject(new Error('not allowed')) }, undefined]) {
      withClipboard(clipboard);
      const root = inFire(standIn([]).fire, () => <ReadyCard endpoint={endpoint} />);
      button(root, words.readyCard.copy)?.click();
      await settled(() => expect(read(root)).toContain(words.readyCard.copyRefused));
      expect(window.getSelection()?.toString()).toBe(endpoint.examples?.[0]?.command);
      expect(read(root)).not.toContain(words.readyCard.copied);
    }
  });
});

describe('a list of facts (D-F13-85, finding 7)', () => {
  const css = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../shared/styles.css'), 'utf8');

  it('is laid out by its own width: a container, with a label beside its value only inside an @container rule', () => {
    expect(/\.facts\s*\{[^}]*container-type:\s*inline-size/.exec(css)).not.toBeNull();
    const side = /@container \(min-width: ([0-9.]+)rem\)\s*\{\s*\.fact\s*\{[^}]*grid-template-columns:\s*minmax\(0, 15rem\)/.exec(css);
    expect(Number(side?.[1])).toBeGreaterThan(17);
    // No rule on the window's width lays a fact out.
    for (const media of css.matchAll(/@media[^{]*\{([\s\S]*?)\n\}/g)) expect(media[1] ?? '').not.toMatch(/\.fact\b/);
  });
});

describe('"none yet" (D-F13-86, finding 9)', () => {
  it("draws the calibration's 404 as the sentence alone, with no refusal", () => {
    const refusal = { kind: 'refused', refusal: { by: 'fire', status: 404, code: 'not_found', reason: null, message: 'there is no such path', exitCode: 44 } } as Outcome<unknown>;
    const root = draw(() => (
      <Shown outcome={refusal} none={(one) => (one.code === 'not_found' ? words.measuredCard.notCalibrated : undefined)}>
        {() => null}
      </Shown>
    ));
    expect(read(root)).toBe(words.measuredCard.notCalibrated);
    expect(root.querySelector('.notice')).toBeNull();
  });
});

describe('inline emphasis (D-F13-87, finding 10)', () => {
  it("draws the contract's **not** as a strong element, and no document's text as markup", () => {
    const root = draw(() => (
      <p>
        <Prose text="a default undo does **not** apply it; a *location* is data; see [`JournalRecord::is_kept_undo`]; <b>x</b> 2 * 3 a_b_c **open" />
      </p>
    ));
    expect(root.querySelector('strong')?.textContent).toBe('not');
    expect(root.querySelector('em')?.textContent).toBe('location');
    expect(root.querySelector('code')?.textContent).toBe('JournalRecord::is_kept_undo');
    expect(root.querySelector('b')).toBeNull();
    expect(read(root)).toBe('a default undo does not apply it; a location is data; see JournalRecord::is_kept_undo; <b>x</b> 2 * 3 a_b_c **open');
  });

  it('splits a sentence into its marks and leaves everything else as written', () => {
    expect(marksOf('`a*b*` and *c*')).toEqual([
      { mark: 'code', text: 'a*b*' },
      { mark: 'text', text: ' and ' },
      { mark: 'em', text: 'c' }
    ]);
    expect(marksOf('* not * emphasis')).toEqual([{ mark: 'text', text: '* not * emphasis' }]);
  });
});

describe('the live connection (D-F13-88, D-F13-92; findings 8, 11)', () => {
  it('names no command, and draws setup and operation events as sentences, never as events it does not know', () => {
    const operation = { event: 'operation', id: '99', data: JSON.stringify({ op_id: 'op_01M7JW2FRC96PQH97CT90821HH', kind: 'kb_sync', state: 'running', started: '2026-11-16T19:06:49.484Z' }) };
    // `hello` opens the stream and is not one of its events; a document as it stood and the machine's readings
    // are the dashboard's, and the setup view keeps them out of this list (D-F13-103).
    const kept = stream.filter((event) => event.event !== 'hello' && !NOT_OF_A_SETUP.includes(event.event));
    expect(kept.length).toBeLessThan(stream.length - 1);
    const root = draw(() => <StreamSection state={{ kind: 'connecting' }} events={[...kept, operation]} />);
    const text = read(root);
    expect(text).not.toContain('fire plan');
    expect(text).not.toContain(words.stream.unknownEvent);
    expect(text).toContain(`${words.events.setup} ${words.events.setupWaits} approval — `);
    expect(text).toContain(`${words.events.setupOffers} plan, pick, approve.`);
    expect(text).toContain(words.events.setupOffersNothing);
    expect(text).toContain(words.operation.running.kb_sync);
  });
});

/**
 * A stand-in Fire for the whole view, answering from `setup-elevated`: `status` as `phase` names it,
 * every other read with its recorded answer, and a command with its recorded answer.
 */
function elevated(phase: () => string, run = (): string => 'run-2'): { fetch: Fetch; seen: string[]; sent: string[] } {
  const seen: string[] = [];
  const sent: string[] = [];
  const named: Record<string, () => string> = {
    '/fire/v1/status': phase,
    '/fire/v1/kb': () => 'load.kb',
    '/fire/v1/brain': () => 'load.brain',
    '/fire/v1/machine': () => 'load.machine',
    '/fire/v1/catalog': () => 'load.catalog',
    '/fire/v1/machine/class': () => 'load.machine-class',
    '/fire/v1/workloads': () => 'load.workloads',
    '/fire/v1/services': () => 'load.services',
    '/fire/v1/active': () => 'load.active',
    '/fire/v1/keys': () => 'load.keys',
    '/fire/v1/undo': () => 'load.undo',
    [`/fire/v1/runs/${RUN}`]: run,
    [`/fire/v1/runs/${RUN}/plan`]: () => 'run-2.plan',
    [`/fire/v1/runs/${RUN}/review`]: () => 'run-2.review',
    [`/fire/v1/runs/${RUN}/journal`]: () => 'run-2.journal',
    [`/fire/v1/runs/${RUN}/approval`]: () => 'approval',
    '/fire/v1/runs': () => 'plan'
  };
  const fetch: Fetch = (input, init) => {
    const path = (typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url).split('?')[0] ?? '';
    seen.push(path);
    if (init?.method === 'POST') sent.push(path);
    if (path === '/fire/v1/events') return new Promise(() => undefined);
    const name = named[path]?.();
    if (name === undefined) return Promise.resolve(new Response('{}', { status: 404, headers: { 'content-type': 'application/json' } }));
    const body = readFileSync(`${folder(SET)}${name}.json`);
    const status = name === 'load.active' ? 404 : name === 'approval' || name === 'plan' ? 202 : 200;
    return Promise.resolve(new Response(body, { status, headers: { 'content-type': 'application/json; charset=utf-8' } }));
  };
  return { fetch, seen, sent };
}

describe('the way to the open step (D-F13-89, finding 13)', () => {
  it('is a link before the timeline that names the step shown and moves focus to its heading, changing no address', async () => {
    const { fetch } = elevated(() => 'status-review');
    const root = draw(() => <SetupView fetch={fetch} />);
    await settled(() => expect(read(root.querySelector('#step-heading'))).toBe(words.steps.numbered({ n: '6', name: words.steps.names.review })));
    const link = root.querySelector('nav .to-step a') as HTMLAnchorElement;
    expect(root.querySelector('nav')?.firstElementChild?.contains(link)).toBe(true);
    expect(read(link)).toBe(words.page.toStep({ name: words.steps.numbered({ n: '6', name: words.steps.names.review }) }));
    const before = location.href;
    link.click();
    await settled(() => expect(document.activeElement?.id).toBe('step-heading'));
    expect(location.href).toBe(before);
  });
});

describe('focus after a command (D-F13-90, finding 14)', () => {
  it('moves to Setting up once "Approve and set up" was sent and the setup moved on', async () => {
    let phase = 'status-review';
    let record = 'run-2';
    const { fetch, sent } = elevated(
      () => phase,
      () => record
    );
    const root = draw(() => <SetupView fetch={fetch} />);
    await settled(() => expect(read(root.querySelector('#step-heading'))).toBe(words.steps.numbered({ n: '6', name: words.steps.names.review })));
    await settled(() => expect(root.querySelector('form.approval input[type="checkbox"]')).not.toBeNull());
    for (const box of all(root, 'form.approval input[type="checkbox"]')) (box as HTMLInputElement).click();
    button(root.querySelector('form.approval') as HTMLElement, words.reviewCard.approve)?.click();
    // The Fire answers the approval, and the setup is then waiting for its restart.
    phase = 'status-waiting-reboot';
    record = 'run-2-waiting';
    button(root.querySelector('dialog') as HTMLElement, words.reviewCard.approveAndSetUp)?.click();
    await settled(() => expect(sent).toContain(`/fire/v1/runs/${RUN}/approval`));
    await settled(() => expect(read(root.querySelector('#step-heading'))).toBe(words.steps.numbered({ n: '7', name: words.steps.names['setting-up'] })));
    await settled(() => expect(document.activeElement?.id).toBe('step-heading'));
  });

  it('does not move when the server alone opens another step', async () => {
    let phase = 'status-review';
    const { fetch } = elevated(
      () => phase,
      () => (phase === 'status-review' ? 'run-2' : 'run-2-waiting')
    );
    const root = draw(() => <SetupView fetch={fetch} />);
    await settled(() => expect(read(root.querySelector('#step-heading'))).toBe(words.steps.numbered({ n: '6', name: words.steps.names.review })));
    const read_again = root.querySelector('header button') as HTMLButtonElement;
    read_again.focus();
    phase = 'status-waiting-reboot';
    read_again.click();
    await settled(() => expect(read(root.querySelector('#step-heading'))).toBe(words.steps.numbered({ n: '7', name: words.steps.names['setting-up'] })));
    expect(document.activeElement).toBe(read_again);
  });
});

describe('a default is not a choice (D-F13-91, finding 15)', () => {
  const list = recorded<BrainList>(SET, 'load.brain');

  it('marks no brain as what Fire does until a person chooses, while the settings name none', () => {
    const unchosen: BrainList = { ...list };
    delete unchosen.selected;
    const root = inFire(standIn(['brain_select']).fire, () => <BrainCard brains={doc(unchosen)} setup={undefined} run={undefined} operation={undefined} />);
    expect(read(root)).toContain(words.brainCard.defaultNone);
    expect(read(root)).toContain(words.brainCard.defaultMark);
    expect(button(root, words.brainCard.useNone)?.classList.contains('primary')).toBe(true);
  });

  it('marks nothing once the settings name a brain', () => {
    // The recorded set never chose one (F12 D-F12-96): the settings name `none` here, as `fire brain set none` stores it.
    const chosen: BrainList = { ...list, selected: { kind: 'none' } as BrainList['selected'] };
    const root = inFire(standIn(['brain_select']).fire, () => <BrainCard brains={doc(chosen)} setup={undefined} run={undefined} operation={undefined} />);
    expect(read(root)).not.toContain(words.brainCard.defaultMark);
    expect(button(root, words.brainCard.useNone)?.classList.contains('primary')).toBe(false);
  });
});
