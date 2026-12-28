// SPDX-License-Identifier: Apache-2.0
// Which step of the setup is open, worked out from the server's words alone (spec F13, D-F13-34,
// A-F13-23).
//
// Until F12 §9's routes are recorded, the statuses here are written from the shapes F12
// D-F12-62 and D-F12-65 state, one or more for each row of the table, with the run states of
// F09. When the recordings exist, every recorded status is walked as well, and each must open
// the step the table names.

import { describe, expect, it } from 'vitest';

import { COMMANDS, commandSteps, openStep, ROWS, situation, STEPS, type Documents, type Situation, type Step } from './steps';

/** A situation in which nothing has happened yet, to change one thing at a time. */
const NEW: Situation = {
  state: 'new',
  operation: undefined,
  setup: { offers: [] },
  run: undefined,
  kbSynced: false,
  brainSelected: false,
  profileSaved: false
};
/** Everything a plan needs is in place, and no run is in hand. */
const READY_TO_PLAN: Situation = { ...NEW, state: 'unconfigured', setup: { offers: ['plan'] }, kbSynced: true, brainSelected: true, profileSaved: true };
const withRun = (run: string, setup: Situation['setup'] = { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', offers: [] }): Situation => ({
  ...READY_TO_PLAN,
  setup,
  run
});

/** One or more situations for each row of the table, with the step it must open. */
const EXAMPLES: { row: number; step: Step; name: string; situation: Situation }[] = [
  { row: 1, step: 'knowledge', name: 'a sync in hand, on a new root', situation: { ...NEW, operation: { kind: 'kb_sync', state: 'running' } } },
  {
    row: 1,
    step: 'knowledge',
    name: 'a sync in hand beside a run in review',
    situation: { ...withRun('REVIEW'), operation: { kind: 'kb_sync', state: 'running' } }
  },
  {
    row: 2,
    step: 'machine',
    name: 'a measurement in hand',
    situation: { ...NEW, kbSynced: true, brainSelected: true, operation: { kind: 'profile_save', state: 'running' } }
  },
  { row: 3, step: 'brain', name: 'a sign-in in hand', situation: { ...READY_TO_PLAN, operation: { kind: 'sign_in', state: 'running' } } },
  {
    row: 3,
    step: 'brain',
    name: 'a run that waits for its brain',
    situation: withRun('PAUSED_BRAIN', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', waiting: 'brain', offers: ['resume'] })
  },
  {
    row: 4,
    step: 'ready',
    name: 'an undo in hand',
    situation: { ...withRun('DONE'), operation: { kind: 'undo', state: 'running', run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB' } }
  },
  {
    row: 5,
    step: 'review',
    name: 'a run in review, waiting for approval, with plan offered beside it',
    situation: withRun('REVIEW', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', waiting: 'approval', offers: ['plan', 'pick', 'approve'] })
  },
  {
    row: 5,
    step: 'review',
    name: 'a run in review that asks a question',
    situation: withRun('REVIEW', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', waiting: 'question', offers: ['plan', 'answer'] })
  },
  {
    row: 5,
    step: 'review',
    // An attended run waits on its question in PLAN (F09 D-F09-113): row 5 holds whatever the stage.
    name: 'a run that waits on its question while it plans',
    situation: withRun('PLAN', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', waiting: 'question', writer: 'self', offers: ['plan', 'answer'] })
  },
  ...(['BENCH', 'TUNE', 'VERIFY', 'PUBLISH'] as const).map((state) => ({
    row: 6,
    step: 'measured' as const,
    name: `a run in ${state}`,
    situation: withRun(state, { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', writer: 'self', offers: ['cancel'] })
  })),
  ...(['EXECUTE', 'WAITING_APPROVAL', 'WAITING_REBOOT', 'ROLLING_BACK', 'FAILED', 'CANCELLED'] as const).map((state) => ({
    row: 7,
    step: 'setting-up' as const,
    name: `a run in ${state}`,
    situation: withRun(state)
  })),
  {
    row: 7,
    step: 'setting-up',
    name: 'a failed run, which offers to carry on or undo',
    situation: withRun('FAILED', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', offers: ['plan', 'resume', 'undo'] })
  },
  {
    row: 7,
    step: 'setting-up',
    name: 'a run another process carries',
    situation: withRun('EXECUTE', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', writer: 'other', holder_pid: 4242, offers: [] })
  },
  {
    row: 8,
    step: 'plan-again',
    name: 'a machine that changed since the run that set it up',
    situation: withRun('DONE', {
      run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB',
      offers: ['plan', 'undo'],
      rerun: { reason: 'PROFILE_CHANGED', planned_for: 'a'.repeat(64), now: 'b'.repeat(64) }
    })
  },
  {
    row: 9,
    step: 'ready',
    name: 'a run that is done, with plan offered beside it',
    situation: withRun('DONE', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', offers: ['plan', 'undo'] })
  },
  { row: 10, step: 'welcome', name: 'a new root', situation: NEW },
  { row: 11, step: 'knowledge', name: 'a root with a run but no release', situation: { ...NEW, state: 'unconfigured', setup: { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', offers: [] } } },
  { row: 11, step: 'knowledge', name: 'a root that is no longer new, never synced', situation: { ...NEW, state: 'unconfigured' } },
  { row: 12, step: 'brain', name: 'a release synced and no brain chosen', situation: { ...NEW, kbSynced: true, setup: { offers: ['plan'] } } },
  {
    row: 13,
    step: 'machine',
    name: 'a brain chosen and the class worked out from a quick look',
    situation: { ...NEW, kbSynced: true, brainSelected: true, setup: { offers: ['plan'] } }
  },
  { row: 14, step: 'what-for', name: 'everything in place and no run', situation: READY_TO_PLAN },
  {
    row: 14,
    step: 'what-for',
    name: 'a run being planned, before its review',
    situation: withRun('PLAN', { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', writer: 'self', offers: [] })
  },
  {
    row: 14,
    step: 'what-for',
    name: 'an operation that ended is not in hand',
    situation: { ...READY_TO_PLAN, operation: { kind: 'kb_sync', state: 'succeeded' } }
  }
];

describe('the step table', () => {
  it('has fourteen rows, tried in order, and ten steps', () => {
    expect(ROWS.map((row) => row.order)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
    expect(STEPS).toEqual(['welcome', 'knowledge', 'brain', 'machine', 'what-for', 'review', 'setting-up', 'measured', 'ready', 'plan-again']);
  });

  it.each(EXAMPLES)('row $row opens $step: $name', ({ row, step, situation: example }) => {
    expect(openStep(example)).toEqual({ step, row });
  });

  it('is shown at least one situation for every row', () => {
    expect([...new Set(EXAMPLES.map((example) => example.row))].sort((a, b) => a - b)).toEqual(ROWS.map((row) => row.order));
  });

  it('never opens a step because `plan` is offered', () => {
    for (const example of EXAMPLES) {
      const offers = example.situation.setup?.offers ?? [];
      const without = { ...example.situation, setup: { ...example.situation.setup, offers: offers.filter((one) => one !== 'plan') } };
      const withPlan = { ...example.situation, setup: { ...example.situation.setup, offers: [...offers.filter((one) => one !== 'plan'), 'plan'] } };
      expect(openStep(without), example.name).toEqual(openStep(withPlan));
    }
  });
});

describe('the commands', () => {
  it('each have a step to be drawn on, and the steps D-F13-34 names for `plan`', () => {
    for (const command of COMMANDS) expect(commandSteps(command).length, command).toBeGreaterThan(0);
    expect(commandSteps('plan')).toEqual(['what-for', 'review', 'plan-again']);
    expect(commandSteps('restart')).toEqual(['setting-up']);
    expect(commandSteps('undo')).toEqual(['setting-up', 'ready']);
  });

  it('are the eight of D-F12-65, in its order', () => {
    expect(COMMANDS).toEqual(['plan', 'pick', 'answer', 'approve', 'cancel', 'resume', 'restart', 'undo']);
  });
});

describe('the situation, read from the documents', () => {
  const documents = (change: Partial<Documents> = {}): Documents => ({
    status: { state: 'unconfigured', setup: { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', offers: ['plan'] } },
    kb: { kind: 'document' },
    brains: { selected: { kind: 'local' } },
    profile: { file: { captured_at: '2026-11-16T10:00:00Z' } },
    run: { state: 'DONE' },
    ...change
  });

  it('takes each value from the document that states it, and nothing else', () => {
    expect(situation(documents())).toEqual({
      state: 'unconfigured',
      operation: undefined,
      setup: { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', offers: ['plan'] },
      run: 'DONE',
      kbSynced: true,
      brainSelected: true,
      profileSaved: true
    });
  });

  it('reads a release that is not synced only from the refusal that says so', () => {
    expect(situation(documents({ kb: { kind: 'refused', code: 'kb_not_synced' } })).kbSynced).toBe(false);
    // Fire not answering is not "not synced": what the page does not know, it does not decide.
    expect(situation(documents({ kb: { kind: 'unreachable' } })).kbSynced).toBe(true);
  });

  it('takes the run state only of the run `setup` names', () => {
    expect(situation(documents({ status: { state: 'unconfigured', setup: { offers: [] } } })).run).toBeUndefined();
    expect(situation(documents({ run: undefined })).run).toBeUndefined();
  });

  it('counts a quick look at the machine as no saved profile', () => {
    expect(situation(documents({ profile: { probed: { depth: 'fast' } } })).profileSaved).toBe(false);
    expect(situation(documents({ brains: { selected: null } })).brainSelected).toBe(false);
  });
});
