// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The page in the pseudo-language (spec F13, D-F13-50, A-F13-30): every catalogue sentence is
// accented and longer, so a sentence of the page's own that did not come from the catalogue is
// one with a plain letter in it. Text that is not the page's — a server's sentence, a word of the
// knowledge base, an identifier, a command, a moment — is marked as such in the markup, and only
// what is marked so is let through.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it, vi } from 'vitest';

import type { ActiveConfig, BrainList, Catalog, HardwareClass, MachineProfile, Operation, Review, RunBench, RunRecord, Services, Tuning } from '../shared/api/fire-v1.gen';
import { PlanAgainCard } from '../setup/cards/PlanAgain';
import { QuestionCard } from '../setup/cards/Question';
import { ReadyCard } from '../setup/cards/Ready';
import { ReviewCard } from '../setup/cards/Review';
import { SettingUpCard } from '../setup/cards/SettingUp';
import { UndoReportShown } from '../setup/cards/Undo';
import { BrainCard } from '../setup/cards/Brain';
import { MachineCard } from '../setup/cards/Machine';
import { WhatForCard } from '../setup/cards/WhatFor';
import { FireProvider, type Fire } from '../setup/fire';
import { NoSession } from '../setup/Page';
import { MeasuredSection } from '../setup/sections/Measured';
import { StreamSection } from '../setup/sections/Stream';
import { SetupView } from '../setup/SetupView';
import { draw } from '../test/dom';
import { CLOSE, OPEN, wordless } from '../test/pseudo';
import { document as recorded, replay, text as recordedText } from '../test/recordings';
import { settled } from '../test/wait';
import { enGB } from './en-GB';
import { common, words } from './locale';

vi.mock('./en-GB', async (original) => {
  const english = await original<typeof import('./en-GB')>();
  const { pseudo: toPseudo } = await import('../test/pseudo');
  return { ...english, enGB: toPseudo(english.enGB) };
});

/** What may hold text that is not the page's own: code, a moment, and what is marked as not to be translated or as another language's. */
const NOT_THE_PAGES = 'code, kbd, samp, pre, time, [translate="no"], [lang]';
const ATTRIBUTES = ['aria-label', 'title', 'alt', 'placeholder', 'aria-description'];

/** Every piece of text on the page that is in no catalogue: its text, and where it is. */
function unaccented(root: HTMLElement): string[] {
  const found: string[] = [];
  const where = (element: Element): string => {
    const path: string[] = [];
    for (let at: Element | null = element; at !== null && at !== root; at = at.parentElement) {
      path.unshift(at.tagName.toLowerCase() + (at.id === '' ? '' : `#${at.id}`));
    }
    return path.slice(-4).join(' > ');
  };
  const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const parent = node.parentElement;
    const text = node.textContent ?? '';
    if (parent === null || wordless(text) || parent.closest(NOT_THE_PAGES) !== null) continue;
    found.push(`${where(parent)}: ${text.trim()}`);
  }
  for (const element of root.querySelectorAll('*')) {
    if (element.closest(NOT_THE_PAGES) !== null) continue;
    for (const name of ATTRIBUTES) {
      const value = element.getAttribute(name);
      if (value !== null && !wordless(value)) found.push(`${where(element)} [${name}]: ${value}`);
    }
  }
  return found;
}

const FOLDER = `${resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/measured')}/`;
const stored = <T,>(name: string): { kind: 'document'; document: T } => ({
  kind: 'document',
  document: JSON.parse(readFileSync(`${FOLDER}${name}.json`, 'utf8')) as T
});

describe('the pseudo-language', () => {
  it('is the catalogue, every sentence accented, marked and longer', () => {
    expect(words.title.startsWith(OPEN) && words.title.endsWith(CLOSE)).toBe(true);
    expect(wordless(words.title)).toBe(true);
    expect(words.lede.length).toBeGreaterThanOrEqual(1.4 * 'This page shows what Ever Fire knows about this machine and the plan it would follow. It only reads. Nothing on this page can change the machine.'.length);
    // A message that takes values returns a sentence of the pseudo-language too.
    expect(wordless(words.catalogue.count({ n: '3' }))).toBe(true);
    // A command between backticks stays a command.
    expect(common.outcome.start).toContain('`fire serve`');
    // The catalogue the page reads is this one: the mock replaced British English.
    expect(enGB.setup.title).toBe(words.title);
  });

  it('finds a sentence that is not in the catalogue', () => {
    const root = draw(() => (
      <p>
        {words.title} Not from the catalogue <code>fire serve</code> <span lang="en">A server's sentence</span>
      </p>
    ));
    expect(unaccented(root)).toEqual(['p: Not from the catalogue']);
  });
});

describe('every part of the page, in the pseudo-language', () => {
  it.each(['edge-empty', 'edge-synced', 'edge-planned', 'beta-empty'])('draws every step over %s with no sentence of its own outside the catalogue', async (set) => {
    const root = draw(() => <SetupView fetch={replay(set)} />);
    await settled(() => expect(root.querySelectorAll('nav button').length).toBe(10));
    for (const step of [...root.querySelectorAll('nav button')] as HTMLButtonElement[]) {
      step.click();
      await settled(() => expect(root.querySelector('main')?.textContent ?? '').not.toContain(common.reading));
      expect(unaccented(root), step.textContent ?? '').toEqual([]);
    }
  });

  it.each(['none', 'refused', 'unreachable', 'lost'] as const)('draws the page with no session (%s) with no sentence of its own outside the catalogue', (why) => {
    expect(unaccented(draw(() => <NoSession why={why} />))).toEqual([]);
  });

  it('draws the cards with commands — a sign-in, a choice of device, the workloads — with no sentence of its own outside the catalogue', () => {
    const fire: Fire = {
      read: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
      send: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
      serves: () => true,
      reading: () => 1
    };
    const brains = recorded<BrainList>('edge-planned', 'brain');
    const machine = recorded<MachineProfile>('edge-planned', 'machine');
    const gpu = { ...(machine.gpus[0] as MachineProfile['gpus'][number]), id: 'gpu:0', name: 'A card' };
    const operation: Operation = {
      op_id: 'op_01M7GRTF7HQN2S8PFBCACN05YB',
      kind: 'sign_in',
      state: 'running',
      started: '2026-11-16T10:00:00Z',
      progress: { user_code: 'WDJB-MJHT', verification_uri: 'https://sign-in.example/device', expires_in_s: 900 }
    };
    const root = draw(() => (
      <FireProvider value={fire}>
        <BrainCard brains={{ kind: 'document', document: brains }} setup={{ run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', waiting: 'brain', offers: ['resume'] }} run={undefined} operation={operation} />
        <MachineCard
          machine={{ kind: 'document', document: { ...machine, gpus: [gpu] } }}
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
          workloads={{ kind: 'document', document: { default: 'chat', workloads: [{ id: 'chat', title: 'Chat', min_context: 8192, sequences: 2, requires_tools: true }, { id: 'bulk' }] } }}
          setup={{ offers: ['plan'] }}
          choices={{ intent: 'balanced', workload: undefined, model: undefined }}
          onChoices={() => undefined}
          device={undefined}
          runIntent={undefined}
          measured
          operation={undefined}
        />
        {/* A machine not measured yet: step 5 asks for the measurement first (D-F13-83). */}
        <WhatForCard
          catalogue={{ kind: 'document', document: recorded<Catalog>('edge-planned', 'catalog') }}
          workloads={{ kind: 'document', document: { default: 'chat', workloads: [{ id: 'chat', title: 'Chat' }] } }}
          setup={{ offers: ['plan'] }}
          choices={{ intent: 'balanced', workload: undefined, model: undefined }}
          onChoices={() => undefined}
          device={undefined}
          runIntent={undefined}
          measured={false}
          operation={undefined}
        />
      </FireProvider>
    ));
    expect(unaccented(root)).toEqual([]);
  });

  it('draws the review, setting up, the endpoint and undo with no sentence of its own outside the catalogue', () => {
    const fire: Fire = {
      read: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
      send: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
      serves: () => true,
      reading: () => 1
    };
    const firstPath = JSON.parse(readFileSync(`${FOLDER}../first-path.review.json`, 'utf8')) as Review;
    const review: Review = {
      ...firstPath,
      grant: 'S2',
      consents: [{ flag: 'large_download', actions: [5] }],
      steps: firstPath.steps.map((step, index) => (index === 0 ? { ...step, safety: 'S3', elevated_because: 'Because.', with_grant: { class: 'S4', variant: 'v' } } : step)),
      totals: { ...firstPath.totals, reboots: 1 },
      // A policy that left two steps to a person, one of a variant the release states no provenance for (D-F13-104).
      policy_refusal: {
        code: 'CONSENT_MISSING',
        detail: 'step 1 comes from the variant `v` of `r`, whose provenance is derived.',
        unverified: firstPath.steps
          .slice(0, 2)
          .map((step, index) => ({ n: step.n, recipe: step.recipe, variant: 'v', ...(index === 0 ? { provenance: 'derived' as const } : {}) }))
      }
    };
    const runId = firstPath.run_id;
    const run = { run_id: runId, state: 'WAITING_REBOOT', intent: 'balanced', constraints: {} } as unknown as RunRecord;
    const event = (data: Record<string, unknown>): { event: string; id: string; data: string } => ({
      event: String(data['type']),
      id: '1',
      data: JSON.stringify({ run_id: runId, seq: 1, at: '2026-11-16T10:00:00Z', ...data })
    });
    const root = draw(() => (
      <FireProvider value={fire}>
        <ReviewCard
          review={{ kind: 'document', document: review }}
          plan={{ kind: 'document', document: { ...firstPath.plan, actions_sha256: 'c'.repeat(64) } }}
          run={run}
          journal={{ kind: 'document', document: { total: 0, records: [] } }}
          setup={{ run_id: runId, offers: ['plan', 'pick', 'approve'] }}
          intent={undefined}
          workload={undefined}
          model={undefined}
        />
        <SettingUpCard
          run={run}
          review={review}
          setup={{ run_id: runId, offers: ['resume', 'restart', 'cancel'] }}
          events={[
            event({ type: 'elevation_requested', n: 2, prompt: 'system' }),
            event({ type: 'progress', n: 5, done: 10, total: 100 }),
            event({ type: 'waiting_reboot', n: 3, hook: 'set', until: 'boot' })
          ]}
        />
        <ReadyCard endpoint={{ base_url: 'http://127.0.0.1:3473/v1', models: [], examples: [{ model: 'm', shell: 'posix', command: 'curl <key>' }] }} />
        <UndoReportShown report={{ runs: [{ run_id: runId, undone: [1], already_undone: [2], kept: [{ undo_ref: 3, files: ['a'] }], left: [{ undo_ref: 4, reason: 'UNDO_IRREVERSIBLE' }], irreversible: [4], unregistered: [] }] }} />
        <PlanAgainCard setup={{ run_id: runId, offers: ['plan'], rerun: { reason: 'PROFILE_CHANGED', planned_for: 'a', now: 'b' } }} run={run} />
      </FireProvider>
    ));
    expect(unaccented(root)).toEqual([]);
  });

  it.each([
    { kind: 'prepared', id: 'question.plugged-in', text: 'Is this laptop usually plugged in?', options: [{ id: 'yes', label: 'Yes' }] },
    { kind: 'free', text: 'Which matters more?', options: ['Speed'] },
    { kind: 'pick', slot: 'text', candidates: [{ id: 'cand.one', refused: 'too big' }] }
  ])('draws the question a run waits on ($kind) with no sentence of its own outside the catalogue', (card) => {
    const fire: Fire = {
      read: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
      send: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
      serves: () => true,
      reading: () => 1
    };
    const runId = 'run_01M7GRTF7HQN2S8PFBCACN05YB';
    const root = draw(() => (
      <FireProvider value={fire}>
        <QuestionCard
          journal={{ kind: 'document', document: { total: 1, records: [{ at: '2026-11-16T10:00:00Z', kind: 'note', run_id: runId, seq: 1, state: 'PLAN', outputs: { code: 'question_asked', slot: 'text', card } }] } }}
          setup={{ run_id: runId, waiting: 'question', offers: ['answer'] }}
        />
      </FireProvider>
    ));
    expect(root.textContent).not.toBe('');
    expect(unaccented(root)).toEqual([]);
  });

  it('draws what was measured with no sentence of its own outside the catalogue', () => {
    const root = draw(() => (
      <MeasuredSection
        served
        runOpen
        servesServing
        tuning={stored<Tuning>('tuning')}
        bench={stored<RunBench>('bench')}
        services={stored<Services>('services')}
        active={stored<ActiveConfig>('active')}
      />
    ));
    expect(unaccented(root)).toEqual([]);
  });

  it('draws the events of a run with no sentence of its own outside the catalogue', () => {
    // The stream a plan made in another process sent, as it was recorded.
    const events = recordedText('edge-live', 'events')
      .split('\n\n')
      .map((block) => Object.fromEntries(block.split('\n').map((line) => [line.slice(0, line.indexOf(':')), line.slice(line.indexOf(':') + 1).trim()])))
      .filter((fields) => fields['event'] !== undefined && fields['data'] !== undefined)
      .map((fields) => ({ event: fields['event'] ?? '', id: fields['id'] ?? '', data: fields['data'] ?? '' }));
    expect(events.length).toBeGreaterThan(5);
    const root = draw(() => <StreamSection state={{ kind: 'connecting' }} events={events} />);
    expect(unaccented(root)).toEqual([]);
  });
});
