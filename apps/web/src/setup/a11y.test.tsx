// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// Accessible by construction and by test (spec F13, D-F13-49, A-F13-29): every step of the page
// over every recorded set, and every card with its commands, keeps the structural rules; moving to
// a step moves focus to its heading; a dialog takes focus and gives it back, and `Escape` closes it
// without acting; the page has one polite region for what a run does. What a screen reader and a
// person with the keyboard alone make of it is left to a manual pass.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { BrainList, Catalog, EndpointStatus, HardwareClass, MachineProfile, Plan, Review, RunRecord } from '../shared/api/fire-v1.gen';
import { structuralProblems } from '../test/a11y';
import { all, draw, read } from '../test/dom';
import { document as recorded, replay } from '../test/recordings';
import { settled } from '../test/wait';
import { BrainCard } from './cards/Brain';
import { MachineCard } from './cards/Machine';
import { QuestionCard } from './cards/Question';
import { ReadyCard } from './cards/Ready';
import { ReviewCard } from './cards/Review';
import { SettingUpCard } from './cards/SettingUp';
import { UndoCard } from './cards/Undo';
import { WhatForCard } from './cards/WhatFor';
import { FireProvider, type Fire } from './fire';
import { SetupView } from './SetupView';

const firstPath = JSON.parse(readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/first-path.review.json'), 'utf8')) as Review;

describe('every step of the page', () => {
  it.each(['edge-empty', 'edge-synced', 'edge-planned', 'beta-empty'])('over %s keeps the structural rules', async (set) => {
    const root = draw(() => <SetupView fetch={replay(set)} />);
    await settled(() => expect(root.querySelectorAll('nav button').length).toBe(10));
    for (const step of [...root.querySelectorAll('nav button')] as HTMLButtonElement[]) {
      step.click();
      await settled(() => expect(read(root.querySelector('main'))).not.toContain('Reading…'));
      expect(structuralProblems(root), read(step)).toEqual([]);
      // Moving to a step is a person's act: focus is on its heading.
      await settled(() => expect(document.activeElement?.id).toBe('step-heading'));
    }
    // One polite region says what the run does; nothing on the page interrupts a person by itself.
    expect(all(root, '.visually-hidden[aria-live="polite"]')).toHaveLength(1);
    expect(all(root, '[aria-live="assertive"]')).toEqual([]);
  });
});

describe('every card with its commands', () => {
  const fire: Fire = {
    read: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
    send: () => Promise.resolve({ kind: 'document', document: {} as never }),
    serves: () => true,
    reading: () => 1
  };
  const runId = firstPath.run_id;
  const review: Review = {
    ...firstPath,
    grant: 'S4',
    consents: [{ flag: 'large_download', actions: [5] }],
    steps: firstPath.steps.map((step, index) => (index === 0 ? { ...step, safety: 'S3', elevated_because: 'Because.', with_grant: { class: 'S4', variant: 'v' } } : step)),
    totals: { ...firstPath.totals, reboots: 1 }
  };
  const run = { run_id: runId, state: 'WAITING_REBOOT', intent: 'balanced', constraints: {} } as unknown as RunRecord;
  const machine = recorded<MachineProfile>('edge-planned', 'machine');
  const endpoint: EndpointStatus = { base_url: 'http://127.0.0.1:3473/v1', models: [], examples: [{ model: 'm', shell: 'posix', command: 'curl <key>' }] };

  function cards(): HTMLElement {
    return draw(() => (
      <FireProvider value={fire}>
        <h1>{words.page.title}</h1>
        <BrainCard
          brains={{ kind: 'document', document: recorded<BrainList>('edge-planned', 'brain') }}
          setup={{ run_id: runId, waiting: 'brain', offers: ['resume'] }}
          run={undefined}
          operation={{ op_id: 'op_01M7GRTF7HQN2S8PFBCACN05YB', kind: 'sign_in', state: 'running', started: '2026-11-16T10:00:00Z', progress: { user_code: 'A-B', verification_uri: 'https://sign-in.example/device', expires_in_s: 60 } }}
        />
        <QuestionCard
          journal={{
            kind: 'document',
            document: {
              total: 1,
              records: [
                {
                  at: '2026-11-16T10:00:00Z',
                  kind: 'note',
                  run_id: runId,
                  seq: 1,
                  state: 'PLAN',
                  outputs: { code: 'question_asked', slot: 'text', card: { kind: 'prepared', id: 'question.x', text: 'Is it plugged in?', options: [{ id: 'yes', label: 'Yes' }] } }
                }
              ]
            }
          }}
          setup={{ run_id: runId, waiting: 'question', offers: ['answer'] }}
        />
        <MachineCard
          machine={{ kind: 'document', document: { ...machine, gpus: [{ ...(machine.gpus[0] as MachineProfile['gpus'][number]), id: 'gpu:0', name: 'A card' }] } }}
          hardwareClass={{ kind: 'document', document: recorded<HardwareClass>('edge-planned', 'machine-class') }}
          classServed
          profileSaved={false}
          operation={undefined}
          run={undefined}
          device={undefined}
          onDevice={() => undefined}
        />
        <WhatForCard
          catalogue={{ kind: 'document', document: recorded<Catalog>('edge-planned', 'catalog') }}
          workloads={{ kind: 'document', document: { default: 'chat', workloads: [{ id: 'chat', title: 'Chat' }] } }}
          setup={{ offers: ['plan'] }}
          choices={{ intent: undefined, workload: undefined, model: undefined }}
          onChoices={() => undefined}
          device={undefined}
          runIntent="balanced"
          measured
          operation={undefined}
        />
        <ReviewCard
          review={{ kind: 'document', document: review }}
          plan={{ kind: 'document', document: { ...firstPath.plan, actions_sha256: 'c'.repeat(64) } as Plan }}
          run={run}
          journal={{ kind: 'document', document: { total: 0, records: [] } }}
          setup={{ run_id: runId, offers: ['plan', 'pick', 'approve'] }}
          intent={undefined}
          workload={undefined}
          model={undefined}
        />
        <SettingUpCard run={run} review={review} setup={{ run_id: runId, offers: ['resume', 'restart', 'cancel'] }} events={[]} />
        <ReadyCard endpoint={endpoint} />
        <UndoCard operation={undefined} />
      </FireProvider>
    ));
  }

  it('keep the structural rules: every control named and labelled, every group of choices a fieldset with a legend', () => {
    expect(structuralProblems(cards(), false)).toEqual([]);
  });

  it('have a dialog that takes focus, gives it back when closed, and does nothing when Escape closes it', () => {
    const root = cards();
    for (const box of all(root, 'input[name="consent"]') as HTMLInputElement[]) box.click();
    const approve = all(root, 'button').find((button) => read(button) === words.reviewCard.approve) as HTMLButtonElement;
    approve.focus();
    approve.click();
    const dialog = approve.closest('.group')?.querySelector('dialog') as HTMLDialogElement;
    expect(dialog.contains(document.activeElement)).toBe(true);
    (all(dialog, 'button').find((button) => read(button) === words.reviewCard.notYet) as HTMLButtonElement).click();
    expect(document.activeElement).toBe(approve);
    approve.click();
    dialog.dispatchEvent(new Event('cancel'));
    expect(document.activeElement).toBe(approve);
  });
});
