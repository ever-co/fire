// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The cards of steps 6 to 10 (spec F13, D-F13-39 … D-F13-47; A-F13-25 … A-F13-28 in part): the
// review's elevated steps and wider grant, the approval and its confirmation, setting up from the
// run's events, what was measured, the endpoint and its key, undo, and planning again — each
// command drawn only where `offers` names it, and each sending exactly what the spec lists.
//
// The review is one `fire plan` wrote (testdata/first-path.review.json); what M4 and M5 add to
// it — a step of class S3 and its reason, a wider grant, the grant and the consents — and the
// documents of F12 §9 are written from their shapes until the recordings of a whole setup exist.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import type { JSX } from 'solid-js';
import { describe, expect, it } from 'vitest';

import { common, words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { EndpointStatus, Operation, Plan, Review, RunJournal, RunRecord, SetupState, UndoList } from '../../shared/api/fire-v1.gen';
import type { StreamEvent } from '../../shared/api/stream';
import { all, draw, read } from '../../test/dom';
import { settled } from '../../test/wait';
import { FireProvider, type Fire } from '../fire';
import { PlanAgainCard } from './PlanAgain';
import { ReadyCard } from './Ready';
import { askedOf, consentsOf, ReviewCard } from './Review';
import { actionStates, SettingUpCard } from './SettingUp';
import { UndoCard } from './Undo';

const RUN_ID = 'run_01M7D9YHM8P96R37RDNE2N0AVM';
const DIGEST = 'c'.repeat(64);
const recordedReview = JSON.parse(
  readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../../testdata/first-path.review.json'), 'utf8')
) as Review;

/** The recorded review, with a step of class S3 and its reason, a wider grant, and what M4 added. */
const BECAUSE = 'No variant without an administrator fits this machine: the recipe installs a system service, which every user shares.';
const review: Review = {
  ...recordedReview,
  grant: 'S2',
  consents: [{ flag: 'large_download', actions: [5] }, { flag: 'licence', actions: [5, 6] }],
  steps: recordedReview.steps.map((step, index) =>
    index === 0 ? { ...step, safety: 'S3', elevated_because: BECAUSE } : index === 1 ? { ...step, with_grant: { class: 'S4', variant: 'with-restart' } } : step
  ),
  actions: (recordedReview.actions ?? []).map((action) => (action.n === 3 ? { ...action, undo: 'irreversible' } : action)),
  totals: { ...recordedReview.totals, elevations: 1, reboots: 1 }
};
const plan = { ...recordedReview.plan, actions_sha256: DIGEST } as Plan;
const run = {
  run_id: RUN_ID,
  state: 'REVIEW',
  intent: 'balanced',
  constraints: { workload: 'chat' },
  kind: 'setup',
  status: 'active',
  slots: ['text'],
  plan_revision: 1,
  created: '2026-11-16T10:00:00Z',
  updated: '2026-11-16T10:00:00Z',
  machine_id: 'mch_01M7D9YHM8P96R37RDNE2N0AVM',
  schema_version: 1,
  policy: { risky_steps: 'ask', reboot: 'ask' }
} as unknown as RunRecord;

interface Sent {
  route: string;
  parameters: Record<string, string>;
  body: unknown;
  key: string | undefined;
}

function standIn(features: string[], documents: Record<string, unknown> = {}, answer: Outcome<unknown> = { kind: 'document', document: {} }): { fire: Fire; sent: Sent[] } {
  const sent: Sent[] = [];
  const fire: Fire = {
    read: (route) => Promise.resolve((route in documents ? { kind: 'document', document: documents[route] } : { kind: 'unexpected', status: 404 }) as never),
    send: (route, parameters, body, options) => {
      sent.push({ route, parameters: { ...parameters }, body, key: options?.idempotencyKey });
      return Promise.resolve(answer as never);
    },
    serves: (feature) => features.includes(feature),
    reading: () => 1
  };
  return { fire, sent };
}
const inFire = (fire: Fire, view: () => JSX.Element): HTMLElement => draw(() => <FireProvider value={fire}>{view()}</FireProvider>);
const doc = <T,>(document: T): Outcome<T> => ({ kind: 'document', document });
const buttons = (root: ParentNode, label: string): HTMLButtonElement[] =>
  all(root as HTMLElement, 'button').filter((one) => read(one) === label || read(one).startsWith(`${label}:`)) as HTMLButtonElement[];
const reviewCard = (fire: Fire, offers: SetupState['offers'], journal?: RunJournal): HTMLElement =>
  inFire(fire, () => (
    <ReviewCard
      review={doc(review)}
      plan={doc(plan)}
      run={run}
      journal={journal === undefined ? undefined : doc(journal)}
      setup={{ run_id: RUN_ID, waiting: 'approval', offers }}
      intent={undefined}
      workload={undefined}
      model={undefined}
    />
  ));

describe('the review (D-F13-39, A-F13-25)', () => {
  const checkpoint: RunJournal['records'][number] = {
    at: run.created, run_id: RUN_ID, seq: 30, kind: 'note', state: 'REVIEW',
    message: '6.67 tokens a second was shown, 6.27 is expected now.',
    outputs: { code: 'reestimate', within: false }
  };

  it('explains a stopped approval before the old plan and sends a new request only on a click', () => {
    const { fire, sent } = standIn(['runs_write']);
    const root = reviewCard(fire, ['plan'], { total: 30, records: [checkpoint] });
    const text = read(root);
    expect(text).toContain(words.reviewCard.changedEstimate);
    expect(text).toContain(checkpoint.message);
    expect(text).not.toContain(words.reviewCard.intro);
    expect(text.indexOf(words.whatFor.planAgain)).toBeLessThan(text.indexOf(BECAUSE));
    const buttonsHere = buttons(root, words.whatFor.planAgain);
    expect(buttonsHere).toHaveLength(1);
    expect(sent).toHaveLength(0);
    buttonsHere[0]?.click();
    expect(sent).toMatchObject([{ route: '/fire/v1/runs', body: { kind: 'setup', workload: 'chat', intent: 'balanced' } }]);
  });

  it('respects the server offers and ignores another run or an estimate inside the approved range', () => {
    const fire = standIn([]).fire;
    expect(buttons(reviewCard(fire, [], { total: 30, records: [checkpoint] }), words.whatFor.planAgain)).toHaveLength(0);
    for (const other of [{ ...checkpoint, run_id: 'other' }, { ...checkpoint, outputs: { code: 'reestimate', within: true } }]) {
      expect(read(reviewCard(fire, ['plan'], { total: 30, records: [other] }))).not.toContain(words.reviewCard.changedEstimate);
    }
  });

  it("says of an S3 step that the system will ask, and why, in the review's words byte for byte with nothing added", () => {
    const root = reviewCard(standIn([]).fire, []);
    const step = root.querySelector('.notice[data-kind="elevated"]') as HTMLElement;
    expect(read(step)).toContain(words.reviewCard.elevated);
    expect(step.querySelector('.because')?.textContent).toBe(BECAUSE);
  });

  it('says an action cannot be undone in words, before its class', () => {
    const root = reviewCard(standIn([]).fire, []);
    const irreversible = all(root, 'li').find((item) => read(item.querySelector('h3, h4, h5, h6')).endsWith(' 3') && item.querySelector('.irreversible') !== null);
    expect(irreversible).toBeDefined();
    const text = read(irreversible);
    expect(text.indexOf(words.reviewCard.cannotBeUndone)).toBeLessThan(text.indexOf(words.plan.safety));
  });

  it('offers a wider grant as a new plan with the same choices and that class, only where plan is offered', () => {
    const none = reviewCard(standIn([]).fire, []);
    expect(buttons(none, words.reviewCard.planWithGrant)).toEqual([]);
    const { fire, sent } = standIn([]);
    const root = reviewCard(fire, ['plan', 'approve']);
    expect(read(root)).toContain(words.reviewCard.withGrant({ class: 'S4' }));
    buttons(root, words.reviewCard.planWithGrant)[0]?.click();
    expect(sent).toHaveLength(1);
    expect(sent[0]?.route).toBe('/fire/v1/runs');
    expect(sent[0]?.body).toEqual({ kind: 'setup', intent: 'balanced', workload: 'chat', max_class: 'S4' });
    expect(sent[0]?.key).toMatch(/^[A-Za-z0-9_-]{32}$/);
    expect(askedOf(run, review)).toEqual({ intent: 'balanced', workload: 'chat' });
  });
});

describe('the approval (D-F13-40, A-F13-25)', () => {
  it('states the grant, lists each consent with nothing ticked, and enables Approve only when every one is', () => {
    const root = reviewCard(standIn([]).fire, ['approve']);
    expect(read(root)).toContain(`${words.reviewCard.grantIs} S2`);
    const boxes = all(root, 'input[name="consent"]') as HTMLInputElement[];
    expect(boxes.map((box) => box.value)).toEqual(['large_download', 'licence']);
    expect(boxes.every((box) => !box.checked)).toBe(true);
    const approve = buttons(root, words.reviewCard.approve)[0] as HTMLButtonElement;
    expect(approve.disabled).toBe(true);
    boxes[0]?.click();
    expect(approve.disabled).toBe(true);
    boxes[1]?.click();
    expect(approve.disabled).toBe(false);
    // The restart: later, chosen; now only with a grant of S4, which this plan was not made at.
    expect((all(root, 'input[name="reboot"]') as HTMLInputElement[]).map((one) => [one.value, one.checked])).toEqual([['later', true]]);
  });

  it("confirms with the review's counts, and sends the plan's digest, the ticked flags and the restart choice, and nothing else", async () => {
    const { fire, sent } = standIn([]);
    const root = reviewCard(fire, ['approve']);
    for (const box of all(root, 'input[name="consent"]') as HTMLInputElement[]) box.click();
    buttons(root, words.reviewCard.approve)[0]?.click();
    const dialog = root.querySelector('dialog') as HTMLDialogElement;
    expect(dialog.open || dialog.hasAttribute('open')).toBe(true);
    const counts = read(dialog);
    expect(counts).toContain(words.reviewCard.confirmPrompts({ n: '1' }));
    expect(counts).toContain(words.reviewCard.confirmRestarts({ n: '1' }));
    expect(counts).toContain(words.reviewCard.confirmIrreversible({ n: '1' }));
    expect(counts).toContain('Estimated download 2.58 GiB');
    expect(counts).toContain(words.plan.reuseFiles);
    expect(counts).not.toContain('Downloaded:');
    expect(sent).toEqual([]);
    buttons(dialog, words.reviewCard.approveAndSetUp)[0]?.click();
    expect(sent).toEqual([
      { route: '/fire/v1/runs/{run_id}/approval', parameters: { run_id: RUN_ID }, body: { actions_sha256: DIGEST, consent: ['licence', 'large_download'], reboot: 'later' }, key: undefined }
    ]);
    await settled(() => expect(read(root)).toContain(words.reviewCard.approved));
  });

  it("lists, for a consent, the actions of an alternate that need it too, as the review states them", () => {
    const withAlternate: Review = {
      ...review,
      consents: [{ flag: 'licence', actions: [], alternates: [{ recipe: 'recipe.x', step: 'fetch', alt: 'mirror', actions: [1, 2] }] }]
    };
    const root = inFire(standIn([]).fire, () => (
      <ReviewCard
        review={doc(withAlternate)}
        plan={doc(plan)}
        run={run}
        journal={undefined}
        setup={{ run_id: RUN_ID, waiting: 'approval', offers: ['approve'] }}
        intent={undefined}
        workload={undefined}
        model={undefined}
      />
    ));
    const consent = (all(root, 'input[name="consent"]')[0] as HTMLInputElement).closest('li');
    expect(read(consent)).toContain(words.reviewCard.neededByAlternate({ actions: '1, 2' }));
    expect(read(consent)).toContain('recipe.x#fetch → mirror');
  });

  it('is not drawn where approve is not offered, and closing the confirmation sends nothing', () => {
    expect(buttons(reviewCard(standIn([]).fire, []), words.reviewCard.approve)).toEqual([]);
    const { fire, sent } = standIn([]);
    const root = reviewCard(fire, ['approve']);
    for (const box of all(root, 'input[name="consent"]') as HTMLInputElement[]) box.click();
    buttons(root, words.reviewCard.approve)[0]?.click();
    buttons(root.querySelector('dialog') as HTMLElement, words.reviewCard.notYet)[0]?.click();
    expect(sent).toEqual([]);
  });

  it('collects the flags from the actions, and says so, where the review lists no consents', () => {
    const { consents: _listed, ...withoutConsents } = review;
    expect(consentsOf(withoutConsents as Review)).toEqual([{ flag: 'large_download', actions: [5], alternates: [], collected: true }]);
  });

  it('says that the list changed when Fire refuses with ACTIONS_CHANGED, and assumes nothing', async () => {
    const refused: Outcome<unknown> = {
      kind: 'refused',
      refusal: { by: 'fire', status: 409, code: 'approval_needed', reason: 'ACTIONS_CHANGED', message: 'The action list changed.', exitCode: 16 }
    };
    const { fire } = standIn([], {}, refused);
    const root = reviewCard(fire, ['approve']);
    for (const box of all(root, 'input[name="consent"]') as HTMLInputElement[]) box.click();
    buttons(root, words.reviewCard.approve)[0]?.click();
    buttons(root.querySelector('dialog') as HTMLElement, words.reviewCard.approveAndSetUp)[0]?.click();
    await settled(() => expect(read(root)).toContain(words.reviewCard.actionsChanged));
    expect(read(root)).toContain('ACTIONS_CHANGED');
    expect(read(root)).toContain(`${common.outcome.exitCode} 16`);
    expect(read(root)).not.toContain(words.reviewCard.approved);
  });
});

describe('what was sent to the brain (D-F13-47)', () => {
  it('lists each brain line of the journal as text, with its tokens and whether it left the machine', () => {
    const journal: RunJournal = {
      total: 1,
      records: [
        {
          at: '2026-11-16T10:00:00Z',
          kind: 'brain',
          run_id: RUN_ID,
          seq: 4,
          state: 'PLAN',
          brain: { kind: 'none', purpose: 'check', tokens: 19, leaves_machine: false }
        }
      ]
    };
    const root = reviewCard(standIn([]).fire, [], journal);
    const section = root.querySelector('.sent-to-brain') as HTMLDetailsElement;
    expect(section.open).toBe(false);
    const text = read(section);
    expect(text).toContain('check');
    expect(text).toContain(`${words.reviewCard.tokens} 19`);
    expect(text).toContain(`${words.reviewCard.leftMachine} no`);
  });
});

describe('setting up (D-F13-41, A-F13-26)', () => {
  const event = (data: Record<string, unknown>, seq: number): StreamEvent => ({
    event: String(data['type']),
    id: String(seq),
    data: JSON.stringify({ run_id: RUN_ID, seq, at: '2026-11-16T10:00:00Z', ...data })
  });
  const carried = (state: string): RunRecord => ({ ...run, state } as RunRecord);

  it('draws the states in order with the current one in words, each action with its state, and a download as sizes', () => {
    const events = [
      event({ type: 'step_started', n: 1, kind: 'fetch', recipe: 'recipe.x' }, 1),
      event({ type: 'step_finished', n: 1, result: 'ok' }, 2),
      event({ type: 'step_started', n: 5, kind: 'fetch', recipe: 'recipe.x' }, 3),
      event({ type: 'progress', n: 5, done: 1_288_490_189, total: 5_046_586_573 }, 4)
    ];
    const root = inFire(standIn([]).fire, () => <SettingUpCard run={carried('EXECUTE')} review={review} setup={{ run_id: RUN_ID, offers: ['cancel'] }} events={events} />);
    const states = all(root, '.run-states li');
    expect(states.map((item) => item.getAttribute('aria-current'))).toEqual(['step', null, null, null, null]);
    expect(read(states[0])).toContain(words.settingUp.here);
    const first = all(root, '.actions-list li')[0];
    expect(read(first)).toContain('ok');
    const download = root.querySelector('progress') as HTMLProgressElement;
    expect(download.getAttribute('value')).toBe('1288490189');
    expect(read(root)).toContain(words.settingUp.bytesOf({ done: '1.20 GiB', total: '4.70 GiB' }));
    expect(actionStates([]).size).toBe(0);
  });

  it('says once, as an alert, that the system is asking for an administrator, and where', () => {
    const events = [event({ type: 'elevation_requested', n: 2, prompt: 'system' }, 1)];
    const root = inFire(standIn([]).fire, () => <SettingUpCard run={carried('EXECUTE')} review={review} setup={{ run_id: RUN_ID, offers: [] }} events={events} />);
    const alerts = all(root, '[role="alert"]');
    expect(alerts).toHaveLength(1);
    expect(read(alerts[0])).toContain(words.settingUp.elevation({ n: '2' }));
    expect(read(alerts[0])).toContain('system — ');
  });

  it('shows a declined prompt with carrying on where offered, a restart with its hook, and "Restart now" only where offered', () => {
    const declined = [event({ type: 'step_finished', n: 2, result: 'failed', code: 'ELEVATION_DECLINED' }, 1)];
    const { fire, sent } = standIn([]);
    const root = inFire(fire, () => <SettingUpCard run={carried('FAILED')} review={review} setup={{ run_id: RUN_ID, offers: ['resume', 'undo'] }} events={declined} />);
    expect(read(root)).toContain(words.settingUp.declined);
    buttons(root, words.settingUp.carryOn)[0]?.click();
    expect(sent).toEqual([{ route: '/fire/v1/runs/{run_id}/resume', parameters: { run_id: RUN_ID }, body: null, key: undefined }]);

    const waiting = [event({ type: 'waiting_reboot', n: 3, hook: 'none', until: 'boot' }, 1)];
    const noRestart = inFire(fire, () => <SettingUpCard run={carried('WAITING_REBOOT')} review={review} setup={{ run_id: RUN_ID, offers: ['resume'] }} events={waiting} />);
    expect(read(noRestart)).toContain(words.settingUp.restartNeeded);
    expect(read(noRestart)).toContain('none — ');
    expect(read(noRestart)).toContain(`${words.settingUp.until} boot — `);
    expect(buttons(noRestart, words.settingUp.restartNow)).toEqual([]);
    const withRestart = inFire(fire, () => <SettingUpCard run={carried('WAITING_REBOOT')} review={review} setup={{ run_id: RUN_ID, offers: ['restart'] }} events={waiting} />);
    buttons(withRestart, words.settingUp.restartNow)[0]?.click();
    expect(sent.filter((one) => one.route.endsWith('/restart'))).toEqual([]);
    buttons(withRestart.querySelector('dialog') as HTMLElement, words.settingUp.restartNow)[0]?.click();
    expect(sent.filter((one) => one.route.endsWith('/restart'))).toHaveLength(1);
  });

  it('draws a run another process carries with no command, and cancels only behind a confirmation', () => {
    const { fire, sent } = standIn([]);
    const other = inFire(fire, () => <SettingUpCard run={carried('EXECUTE')} review={review} setup={{ run_id: RUN_ID, writer: 'other', holder_pid: 4242, offers: ['cancel'] }} events={[]} />);
    expect(read(other)).toContain(words.settingUp.otherWriter);
    expect(all(other, 'button')).toEqual([]);
    const own = inFire(fire, () => <SettingUpCard run={carried('EXECUTE')} review={review} setup={{ run_id: RUN_ID, writer: 'self', offers: ['cancel'] }} events={[]} />);
    buttons(own, words.settingUp.cancel)[0]?.click();
    expect(sent).toEqual([]);
    expect(read(own.querySelector('dialog'))).toContain(words.settingUp.cancelWhat);
    buttons(own.querySelector('dialog') as HTMLElement, words.settingUp.cancel)[0]?.click();
    expect(sent).toEqual([{ route: '/fire/v1/runs/{run_id}/cancel', parameters: { run_id: RUN_ID }, body: null, key: undefined }]);
  });
});

describe('ready: the endpoint card (D-F13-43, A-F13-27)', () => {
  const endpoint: EndpointStatus = {
    base_url: 'http://127.0.0.1:3473/v1',
    models: [
      { model: 'qwen3.5-4b', serving: true, resident: true, service_id: 'svc_01M7DHT1FBEBN1NRNMTASVP54F', slot: 'text' },
      { model: 'other-model', serving: false, reason: 'It is loaded when asked for.', resident: false, service_id: 'svc_01M7DHT1FBEBN1NRNMTASVP55F', slot: 'text' }
    ],
    examples: [{ model: 'qwen3.5-4b', shell: 'powershell', command: 'curl.exe -H "Authorization: Bearer <key>" http://127.0.0.1:3473/v1/chat/completions' }]
  };
  const KEY = `fire_key_${'0'.repeat(40)}`;

  it("shows the base address, each model and why one is not serving, and the commands with <key> until a key is made", () => {
    const root = inFire(standIn([]).fire, () => <ReadyCard endpoint={endpoint} />);
    const text = read(root);
    expect(text).toContain('http://127.0.0.1:3473/v1');
    expect(text).toContain('It is loaded when asked for.');
    expect(root.querySelector('pre')?.textContent).toContain('Bearer <key>');
  });

  it('makes a key with the name given and a key per press, shows it once, and puts it in place of <key>, nowhere else', async () => {
    const made = { key: KEY, key_id: 'key_01M7DHT1FBEBN1NRNMTASVP54F', name: 'Set up from the browser' };
    const { fire, sent } = standIn(['keys'], { '/fire/v1/keys': { keys: [{ key_id: made.key_id, name: made.name, created: '2026-11-16T10:00:00Z' }] } }, { kind: 'document', document: made });
    const root = inFire(fire, () => <ReadyCard endpoint={endpoint} />);
    buttons(root, words.readyCard.makeKey)[0]?.click();
    expect(sent[0]?.route).toBe('/fire/v1/keys');
    expect(sent[0]?.body).toEqual({ name: words.readyCard.keyName });
    expect(sent[0]?.key).toMatch(/^[A-Za-z0-9_-]{32}$/);
    await settled(() => expect(read(root)).toContain(words.readyCard.keyOnce));
    expect(root.querySelector('pre.key')?.textContent).toBe(KEY);
    expect(all(root, 'pre').filter((pre) => pre.textContent?.includes('curl.exe')).map((pre) => pre.textContent)).toEqual([
      `curl.exe -H "Authorization: Bearer ${KEY}" http://127.0.0.1:3473/v1/chat/completions`
    ]);
    expect(buttons(root, words.readyCard.makeKey)).toEqual([]);
    await settled(() => expect(read(root)).toContain(made.name));
  });
});

describe('undo (D-F13-44, A-F13-28)', () => {
  const list: UndoList = {
    runs: [
      { run_id: 'run_01M7DHT1FBEBN1NRNMTASVP54F', open: 5, kept: 1, kept_bytes: 2_765_995_415, may_undo: true },
      { run_id: RUN_ID, open: 2, kept: 0, kept_bytes: 0, may_undo: false }
    ]
  };

  it('lists the runs with effects in their order, Undo on exactly those that may be undone, with the models kept unless ticked', () => {
    const { fire, sent } = standIn(['undo'], { '/fire/v1/undo': list });
    const root = inFire(fire, () => <UndoCard operation={undefined} />);
    return settled(() => expect(all(root, '.cards > li')).toHaveLength(2)).then(() => {
      const items = all(root, '.cards > li');
      expect(read(items[0])).toContain(words.undoCard.holds({ open: '5', kept: '1' }));
      expect(buttons(items[0] as HTMLElement, words.undoCard.undo)).toHaveLength(2);
      expect(buttons(items[1] as HTMLElement, words.undoCard.undo)).toEqual([]);
      buttons(items[0] as HTMLElement, words.undoCard.undo)[0]?.click();
      const dialog = items[0]?.querySelector('dialog') as HTMLElement;
      expect(read(dialog)).toContain('2.58 GiB');
      buttons(dialog, words.undoCard.undo)[0]?.click();
      expect(sent).toEqual([{ route: '/fire/v1/runs/{run_id}/undo', parameters: { run_id: 'run_01M7DHT1FBEBN1NRNMTASVP54F' }, body: { models: false }, key: undefined }]);
    });
  });

  it("draws the undo's report as `fire undo` prints it, what was left and why included", async () => {
    const operation: Operation = {
      op_id: 'op_01M7GRTF7HQN2S8PFBCACN05YB',
      kind: 'undo',
      state: 'succeeded',
      started: '2026-11-16T10:00:00Z',
      finished: '2026-11-16T10:01:00Z',
      run_id: RUN_ID,
      result: {
        runs: [
          {
            run_id: RUN_ID,
            undone: [4, 3],
            already_undone: [],
            kept: [{ undo_ref: 2, files: ['models/a.gguf'] }],
            left: [{ undo_ref: 1, reason: 'UNDO_IRREVERSIBLE' }],
            irreversible: [1],
            unregistered: []
          }
        ]
      }
    };
    const root = inFire(standIn(['undo'], { '/fire/v1/undo': { runs: [] } }).fire, () => <UndoCard operation={operation} />);
    await settled(() => expect(read(root)).toContain(words.undoCard.nothing));
    const text = read(root);
    expect(text).toContain(words.undoCard.undone({ n: '2' }));
    expect(text).toContain('models/a.gguf');
    expect(text).toContain(`${words.undoCard.left({ record: '1' })} UNDO_IRREVERSIBLE`);
  });
});

describe('plan again (D-F13-45, A-F13-28)', () => {
  it('says the machine changed and plans again with the published run’s intent and workload, where offered', () => {
    const { fire, sent } = standIn([]);
    const rerun: SetupState = { run_id: RUN_ID, offers: ['plan', 'undo'], rerun: { reason: 'PROFILE_CHANGED', planned_for: 'a'.repeat(64), now: 'b'.repeat(64) } };
    const root = inFire(fire, () => <PlanAgainCard setup={rerun} run={{ ...run, state: 'DONE' } as RunRecord} />);
    expect(read(root)).toContain(words.planAgainCard.changed);
    expect(read(root)).not.toContain('a'.repeat(64));
    buttons(root, words.planAgainCard.plan)[0]?.click();
    expect(sent[0]?.body).toEqual({ kind: 'setup', intent: 'balanced', workload: 'chat' });
    const notOffered = inFire(fire, () => <PlanAgainCard setup={{ ...rerun, offers: [] }} run={run} />);
    expect(buttons(notOffered, words.planAgainCard.plan)).toEqual([]);
  });
});

