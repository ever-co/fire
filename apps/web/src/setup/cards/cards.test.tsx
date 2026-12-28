// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The cards of steps 1 to 5 (spec F13, D-F13-35 … D-F13-38, D-F13-60; A-F13-24 in part): what each
// draws from the server's documents, which commands it draws — only those the server serves and
// offers — and exactly what each one sends.
//
// The documents are the recorded ones of `edge-planned`, with what F12 §9 adds written from its
// shapes (`Status.setup`, an `Operation`, `Workloads`) until the recordings of a whole setup exist.
// A command goes to a stand-in `Fire` that writes down what was sent.

import type { JSX } from 'solid-js';
import { describe, expect, it } from 'vitest';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { BrainList, Catalog, HardwareClass, KbStatus, MachineProfile, Operation, SetupState, Workloads } from '../../shared/api/fire-v1.gen';
import { size } from '../../shared/format';
import { all, draw, read } from '../../test/dom';
import { document as recorded, replay } from '../../test/recordings';
import { settled } from '../../test/wait';
import { FireProvider, type Fire } from '../fire';
import { BrainCard, choiceOf } from './Brain';
import { KnowledgeCard } from './Knowledge';
import { MachineCard, PROCESSOR } from './Machine';
import { WelcomeCard } from './Welcome';
import { WhatForCard, type Choices } from './WhatFor';

interface Sent {
  route: string;
  parameters: Record<string, string>;
  body: unknown;
  key: string | undefined;
}

/** A stand-in for Fire: documents from a recorded set, commands written down and answered as told. */
function standIn(features: string[], answer: (route: string) => Outcome<unknown> = () => ({ kind: 'document', document: {} })): { fire: Fire; sent: Sent[]; asked: string[] } {
  const sent: Sent[] = [];
  const asked: string[] = [];
  const recordedSet = replay('edge-planned', asked);
  const fire: Fire = {
    read: (route, parameters, query) =>
      import('../../shared/api/client').then(({ get }) => get(route, parameters, { fetch: recordedSet, ...(query === undefined ? {} : { query }) })),
    send: (route, parameters, body, options) => {
      sent.push({ route, parameters: { ...parameters }, body, key: options?.idempotencyKey });
      return Promise.resolve(answer(route) as never);
    },
    serves: (feature) => features.includes(feature),
    reading: () => 1
  };
  return { fire, sent, asked };
}

const inFire = (fire: Fire, view: () => JSX.Element): HTMLElement => draw(() => <FireProvider value={fire}>{view()}</FireProvider>);
const doc = <T,>(document: T): Outcome<T> => ({ kind: 'document', document });
const button = (root: HTMLElement, label: string): HTMLButtonElement | undefined =>
  all(root, 'button').find((one) => read(one) === label || read(one).startsWith(`${label}:`)) as HTMLButtonElement | undefined;

/**
 * The recorded list, each row with what a choice of it is as the server now says it (F12 D-F12-86): the rows were
 * recorded before the field, and the mapping is the server's — written out here as it gives it, never worked out.
 */
const brains: BrainList = (() => {
  const list = recorded<BrainList>('edge-planned', 'brain');
  const said: Record<string, Pick<BrainList['brains'][number], 'choice' | 'needs' | 'command'>> = {
    'brain.ever-api': { choice: 'ever', needs: 'sign_in' },
    'brain.own-key': { choice: 'byok', needs: 'terminal', command: 'fire brain set byok' }
  };
  return { ...list, brains: list.brains.map((brain) => ({ ...brain, ...(said[brain.id] ?? (brain.kind === 'local' ? { choice: 'local' } : {})) })) };
})();
const machine = recorded<MachineProfile>('edge-planned', 'machine');
const hardwareClass = recorded<HardwareClass>('edge-planned', 'machine-class');
const catalogue = recorded<Catalog>('edge-planned', 'catalog');
const RUN_ID = 'run_01M7GRTF7HQN2S8PFBCACN05YB';

describe('the welcome (D-F13-35)', () => {
  it('says what Fire will do, what leaves the machine, that nothing is shared, and that it can be undone, before anything is fetched', () => {
    const { fire, asked } = standIn(['kb_sync']);
    let started = 0;
    const root = inFire(fire, () => <WelcomeCard onStart={() => (started += 1)} starting={false} />);
    const text = read(root);
    for (const sentence of [words.welcome.what, words.welcome.shares, words.welcome.undo, words.welcome.warranty]) expect(text).toContain(sentence);
    expect(text).toContain('What leaves this machine, and to whom');
    expect(asked).toEqual([]);
    button(root, words.welcome.start)?.click();
    expect(started).toBe(1);
  });
});

describe('the knowledge card (D-F13-34, D-F13-100)', () => {
  const kb = recorded<KbStatus>('edge-planned', 'kb');
  const idle = { state: { kind: 'idle' } as const, send: () => undefined };
  const TIER_BYTES = 16_812_544;

  function knowledge(features: string[], candidates: KbStatus['candidates']): { root: HTMLElement; pressed: () => number } {
    const { fire } = standIn(features);
    let pressed = 0;
    const root = inFire(fire, () => (
      <KnowledgeCard
        kb={doc({ ...kb, candidates })}
        status={undefined}
        operation={undefined}
        sync={idle}
        candidates={{
          state: { kind: 'idle' },
          send: () => {
            pressed += 1;
          }
        }}
      />
    ));
    return { root, pressed: () => pressed };
  }

  it("offers the release's model candidates by a button that says what they cost, and fetches only when it is pressed", () => {
    const { root, pressed } = knowledge(['kb_sync', 'kb_candidates'], { on_disk: false, bytes: TIER_BYTES, stale: 0, taken: 0 });
    const label = words.knowledgeCard.candidates({ size: size(TIER_BYTES) });
    expect(pressed()).toBe(0);
    button(root, label)?.click();
    expect(pressed()).toBe(1);
  });

  it('offers no fetch where the tier is on this machine, where the release has none, or where the server does not serve it', () => {
    const label = words.knowledgeCard.candidates({ size: size(TIER_BYTES) });
    expect(button(knowledge(['kb_sync', 'kb_candidates'], { on_disk: true, bytes: TIER_BYTES, stale: 0, taken: 0 }).root, label)).toBeUndefined();
    expect(button(knowledge(['kb_sync', 'kb_candidates'], null).root, label)).toBeUndefined();
    expect(button(knowledge(['kb_sync'], { on_disk: false, bytes: TIER_BYTES, stale: 0, taken: 0 }).root, label)).toBeUndefined();
  });
});

describe('the brain card (D-F13-37)', () => {
  it("lists the brains in the server's order, marks the one the settings name, and chooses one by the contract's kind and its id", async () => {
    const { fire, sent } = standIn(['brain_select']);
    const list: BrainList = { ...brains, selected: { kind: 'local', brain_id: 'brain.qwen3-5-4b' } };
    const root = inFire(fire, () => <BrainCard brains={doc(list)} setup={{ offers: [] }} run={undefined} operation={undefined} />);
    const titles = all(root, '#brains .cards > li').map((item) => read(item.querySelector('h3, h4')));
    expect(titles).toEqual(brains.brains.map((brain) => brain.title));
    const chosen = all(root, '#brains .cards > li').filter((item) => item.querySelector('.chosen') !== null);
    expect(chosen.map((item) => read(item.querySelector('h3, h4')))).toEqual(['Qwen3.5 4B on this machine']);
    const local = brains.brains.find((brain) => brain.kind === 'local');
    if (local === undefined) throw new Error('the recorded list has no local brain');
    const item = all(root, '#brains .cards > li').find((one) => read(one).includes(local.title)) as HTMLElement;
    (item.querySelector('button') as HTMLButtonElement).click();
    expect(sent).toEqual([{ route: '/fire/v1/brain/selection', parameters: {}, body: { kind: 'local', id: local.id }, key: undefined }]);
    await settled(() => expect(read(root)).toContain(words.brainCard.chosen));
    button(root, words.brainCard.useNone)?.click();
    expect(sent.at(-1)?.body).toEqual({ kind: 'none' });
  });

  it('offers every brain it can choose by the kind the server says, the command for a key of your own, and nothing for one below its minimum (D-F13-80)', () => {
    const { fire, sent } = standIn(['brain_select']);
    const local = brains.brains.find((brain) => brain.choice === 'local') as BrainList['brains'][number];
    const below: BrainList = { ...brains, brains: [{ ...local, meets_minimum: false }, ...brains.brains.filter((brain) => brain.choice !== 'local')] };
    const root = inFire(fire, () => <BrainCard brains={doc(below)} setup={{ offers: [] }} run={undefined} operation={undefined} />);
    const first = all(root, '#brains .cards > li')[0] as HTMLElement;
    expect(first.querySelector('button')).toBeNull();
    expect(read(first)).toContain(words.brainCard.belowNoChoice);
    // The hosted brain is chosen like any other, with the sentence that it needs a sign-in.
    const hosted = all(root, '#brains .cards > li').find((one) => read(one).includes('Ever API brain')) as HTMLElement;
    expect(read(hosted)).toContain(words.brainCard.needsSignIn);
    (hosted.querySelector('button') as HTMLButtonElement).click();
    expect(sent.at(-1)?.body).toEqual({ kind: 'ever', id: 'brain.ever-api' });
    // A key of one's own is the terminal's: its command, and no button.
    const own = all(root, '#brains .cards > li').find((one) => read(one).includes('Your own provider key')) as HTMLElement;
    expect(own.querySelector('button')).toBeNull();
    expect(read(own.querySelector('code.command'))).toBe('fire brain set byok');
    // The page maps no word of the knowledge base to a kind: a row the server gives no choice has none.
    expect(choiceOf({ ...local, choice: undefined })).toBeUndefined();
    expect(choiceOf({ ...local, kind: 'cloud', choice: 'local' })).toEqual({ kind: 'local', id: local.id });
    const unnamed = inFire(fire, () => <BrainCard brains={doc({ ...brains, brains: [{ ...local, choice: undefined }] })} setup={{ offers: [] }} run={undefined} operation={undefined} />);
    expect(read(unnamed)).toContain('fire brain set chooses it in a terminal');
  });

  it('draws no command at all on a server that does not take the choice', () => {
    const { fire } = standIn([]);
    const root = inFire(fire, () => <BrainCard brains={doc(brains)} setup={{ offers: [] }} run={undefined} operation={undefined} />);
    expect(all(root, 'button')).toEqual([]);
    expect(read(root)).toContain('fire brain set byok');
  });

  it("shows the sign-in's code in large type and its address as a link of the whole address, never sending a token", () => {
    const { fire, sent } = standIn(['sign_in']);
    const operation: Operation = {
      op_id: 'op_01M7GRTF7HQN2S8PFBCACN05YB',
      kind: 'sign_in',
      state: 'running',
      started: '2026-11-16T10:00:00Z',
      progress: { user_code: 'WDJB-MJHT', verification_uri: 'https://sign-in.example/device', expires_in_s: 900 }
    };
    const root = inFire(fire, () => <BrainCard brains={doc(brains)} setup={{ offers: [] }} run={undefined} operation={operation} />);
    button(root, words.brainCard.signIn)?.click();
    expect(sent).toEqual([{ route: '/fire/v1/auth/device', parameters: {}, body: null, key: undefined }]);
    expect(read(root.querySelector('.sign-in .code'))).toBe('WDJB-MJHT');
    const link = root.querySelector('.sign-in a') as HTMLAnchorElement;
    expect(read(link)).toBe('https://sign-in.example/device');
    expect(link.getAttribute('href')).toBe('https://sign-in.example/device');
    expect(link.getAttribute('rel')).toBe('noopener noreferrer');
    expect(link.getAttribute('referrerpolicy')).toBe('no-referrer');
    expect(link.getAttribute('target')).toBe('_blank');
    expect(read(root)).toContain(words.brainCard.codeLife({ seconds: '900' }));
  });

  it('shows a run that waits for its brain with carrying on only where offered', () => {
    const { fire, sent } = standIn(['brain_select']);
    const waiting: SetupState = { run_id: RUN_ID, waiting: 'brain', offers: ['resume'] };
    const root = inFire(fire, () => <BrainCard brains={doc(brains)} setup={waiting} run={undefined} operation={undefined} />);
    expect(read(root)).toContain(words.brainCard.waiting);
    button(root, words.brainCard.carryOn)?.click();
    expect(sent).toEqual([{ route: '/fire/v1/runs/{run_id}/resume', parameters: { run_id: RUN_ID }, body: null, key: undefined }]);
    const notOffered = inFire(fire, () => <BrainCard brains={doc(brains)} setup={{ ...waiting, offers: [] }} run={undefined} operation={undefined} />);
    expect(button(notOffered, words.brainCard.carryOn)).toBeUndefined();
  });
});

describe('the machine card (D-F13-36, D-F13-60)', () => {
  const gpu = { ...(machine.gpus[0] ?? ({} as MachineProfile['gpus'][number])), id: 'gpu:pci:0000:c1:00.0', name: 'A card', vram_total_bytes: 8 * 1024 ** 3 };
  const withCard: MachineProfile = { ...machine, gpus: [gpu] };

  it('says it is a quick look until a profile is saved, and measures when asked', () => {
    const { fire, sent } = standIn(['profile_save', 'machine_class']);
    const root = inFire(fire, () => (
      <MachineCard machine={doc(machine)} hardwareClass={doc(hardwareClass)} classServed profileSaved={false} operation={undefined} run={undefined} device={undefined} onDevice={() => undefined} />
    ));
    expect(read(root)).toContain(words.machineCard.quickLook);
    button(root, words.machineCard.measure)?.click();
    expect(sent).toEqual([{ route: '/fire/v1/machine/profile', parameters: {}, body: null, key: undefined }]);
  });

  it("lists each device with its memory, marks the one the knowledge base's rules choose, and hands up the person's pick", () => {
    const { fire } = standIn(['machine_class']);
    const picked: string[] = [];
    const best: HardwareClass = { ...hardwareClass, best_device_id: gpu.id };
    const root = inFire(fire, () => (
      <MachineCard machine={doc(withCard)} hardwareClass={doc(best)} classServed profileSaved operation={undefined} run={undefined} device={undefined} onDevice={(one) => picked.push(one)} />
    ));
    const options = all(root, 'input[name="device"]') as HTMLInputElement[];
    expect(options.map((one) => one.value)).toEqual([gpu.id, PROCESSOR]);
    expect(options.map((one) => one.checked)).toEqual([true, false]);
    expect(read(options[0]?.closest('label'))).toContain(words.machineCard.bestMark);
    expect(read(options[0]?.closest('label'))).toContain('8.00 GiB');
    options[1]?.click();
    expect(picked).toEqual([PROCESSOR]);
  });

  it('draws each measurement with its unit and the note the probe gave it, never a bare number', () => {
    const { fire } = standIn([]);
    const measured: MachineProfile = {
      ...machine,
      measurements: {
        taken_at: '2026-11-16T10:00:00Z',
        on_ac: true,
        battery_percent: null,
        entries: [
          { kind: 'memory_bandwidth', value: 21.5, unit: 'gbps', duration_ms: 900, on_ac: true, note: 'Measured while other programs were busy.' },
          { kind: 'gpu_memory_budget', value: 8 * 1024 ** 3, unit: 'bytes', duration_ms: 10, on_ac: true, device_id: 'gpu:0' }
        ]
      }
    };
    const root = inFire(fire, () => (
      <MachineCard machine={doc(measured)} hardwareClass={doc(hardwareClass)} classServed profileSaved operation={undefined} run={undefined} device={undefined} onDevice={() => undefined} />
    ));
    const items = all(root, '.plain > li').filter((item) => read(item).startsWith('memory_bandwidth') || read(item).startsWith('gpu_memory_budget'));
    expect(read(items[0])).toContain('21.5 gbps');
    expect(read(items[0])).toContain('Measured while other programs were busy.');
    expect(read(items[1])).toContain('8.00 GiB');
    expect(read(items[1])).toContain(`${words.machineCard.measuredOn} gpu:0`);
  });

  it('draws no choice of device on a machine with one', () => {
    const { fire } = standIn([]);
    const root = inFire(fire, () => (
      <MachineCard machine={doc({ ...machine, gpus: [] })} hardwareClass={doc(hardwareClass)} classServed profileSaved operation={undefined} run={undefined} device={undefined} onDevice={() => undefined} />
    ));
    expect(root.querySelector('input[name="device"]')).toBeNull();
  });
});

describe('what it is for (D-F13-38)', () => {
  const workloads: Workloads = {
    default: 'chat',
    workloads: [
      { id: 'chat', title: 'Chat', summary: 'Talking with a model.', min_context: 8192, sequences: 1 },
      { id: 'agents', title: 'Agents', summary: 'Models that call tools.', requires_tools: true },
      { id: 'bulk-notes' }
    ]
  };
  const setup = (offers: SetupState['offers']): SetupState => ({ offers });

  function card(features: string[], offers: SetupState['offers'], device?: string, answer?: (route: string) => Outcome<unknown>): { root: HTMLElement; sent: Sent[]; asked: string[] } {
    const { fire, sent, asked } = standIn(features, answer);
    let choices: Choices = { intent: undefined, workload: undefined, model: undefined };
    const root = inFire(fire, () => (
      <WhatForCard
        catalogue={doc(catalogue)}
        workloads={doc(workloads)}
        setup={setup(offers)}
        choices={choices}
        onChoices={(next) => {
          choices = next;
        }}
        device={device}
        runIntent="balanced"
        measured
        operation={undefined}
      />
    ));
    return { root, sent, asked };
  }

  it("offers the five intents and the release's workloads in their order, the default chosen, one without words drawn by its id", () => {
    const { root } = card(['workloads'], []);
    expect((all(root, 'input[name="intent"]') as HTMLInputElement[]).map((one) => one.value)).toEqual(['fastest', 'faster', 'balanced', 'smarter', 'smartest']);
    const choices = all(root, 'input[name="workload"]') as HTMLInputElement[];
    expect(choices.map((one) => one.value)).toEqual(['chat', 'agents', 'bulk-notes']);
    expect(choices.map((one) => one.checked)).toEqual([true, false, false]);
    const last = choices[2]?.closest('li');
    expect(read(last)).toContain('bulk-notes');
    expect(read(last)).toContain(words.whatFor.noWords);
    expect(read(choices[0]?.closest('li'))).toContain(words.whatFor.needsContext({ tokens: '8,192' }));
    expect(read(choices[1]?.closest('li'))).toContain(words.whatFor.needsTools);
  });

  it("draws the workloads disabled, with the sentence, where the server ranks for its default alone", () => {
    const { root } = card([], []);
    expect(root.querySelector('fieldset[disabled]')).not.toBeNull();
    expect(read(root)).toContain(words.whatFor.workloadsNotServed);
  });

  it('draws "Plan" only when offered, and sends the intent, the workload, the device and no slots, with one key per press', async () => {
    expect(button(card(['workloads'], []).root, words.whatFor.plan)).toBeUndefined();
    const { root, sent } = card(['workloads'], ['plan'], 'gpu:pci:0000:c1:00.0');
    button(root, words.whatFor.plan)?.click();
    await settled(() => expect(sent.length).toBe(1));
    expect(sent[0]?.route).toBe('/fire/v1/runs');
    expect(sent[0]?.body).toEqual({ kind: 'setup', intent: 'balanced', workload: 'chat', device: 'gpu:pci:0000:c1:00.0' });
    expect(sent[0]?.key).toMatch(/^[A-Za-z0-9_-]{32}$/);
    await settled(() => expect(read(root)).toContain(words.whatFor.asked));
    button(root, words.whatFor.plan)?.click();
    await settled(() => expect(sent.length).toBe(2));
    // Answered: the next press is a new request, with a new key.
    expect(sent[1]?.key).not.toBe(sent[0]?.key);
  });

  it('sends the same key again after a request that did not complete', async () => {
    const { root, sent } = card([], ['plan'], undefined, () => ({ kind: 'unreachable', saidBy: 'browser', reason: null, message: null }));
    button(root, words.whatFor.plan)?.click();
    await settled(() => expect(read(root)).toContain('Fire is not answering.'));
    button(root, words.whatFor.plan)?.click();
    await settled(() => expect(sent.length).toBe(2));
    expect(sent[1]?.key).toBe(sent[0]?.key);
    expect(sent[0]?.body).toEqual({ kind: 'setup', intent: 'balanced' });
  });

  it('asks the judged catalogue for the device the person picked, in the shape the server takes', async () => {
    const { asked } = card(['catalog_models'], [], 'gpu:pci:0000:c1:00.0');
    await settled(() => expect(asked.some((path) => path.startsWith('/fire/v1/catalog/models?'))).toBe(true));
    expect(asked.find((path) => path.startsWith('/fire/v1/catalog/models?'))).toBe('/fire/v1/catalog/models?slot=text&intent=balanced&device=gpu%3Apci%3A0000%3Ac1%3A00.0');
  });

  it('sends a hub repository typed in place of a model picked from the list, and the switch for the untested (D-F13-100)', async () => {
    const { fire, sent } = standIn(['workloads']);
    const chosen: Choices[] = [];
    const start: Choices = { intent: undefined, workload: undefined, model: 'model.picked', hub: 'bullerwins/translategemma-4b-it-GGUF', untested: true };
    const root = inFire(fire, () => (
      <WhatForCard
        catalogue={doc(catalogue)}
        workloads={doc(workloads)}
        setup={setup(['plan'])}
        choices={start}
        onChoices={(next) => chosen.push(next)}
        device={undefined}
        runIntent="balanced"
        measured
        operation={undefined}
      />
    ));
    const hub = root.querySelector('#what-for-hub') as HTMLInputElement;
    expect(hub.value).toBe('bullerwins/translategemma-4b-it-GGUF');
    expect(read(root)).toContain(words.whatFor.hubHint);
    button(root, words.whatFor.plan)?.click();
    await settled(() => expect(sent.length).toBe(1));
    expect(sent[0]?.body).toEqual({ kind: 'setup', intent: 'balanced', workload: 'chat', model: 'bullerwins/translategemma-4b-it-GGUF', untested: true });
    // What is typed is handed up trimmed; an empty box names no repository.
    hub.value = '  unsloth/Qwen3.5-9B-GGUF:Q4_K_M ';
    hub.dispatchEvent(new Event('change'));
    expect(chosen.at(-1)?.hub).toBe('unsloth/Qwen3.5-9B-GGUF:Q4_K_M');
    hub.value = ' ';
    hub.dispatchEvent(new Event('change'));
    expect(chosen.at(-1)?.hub).toBeUndefined();
    const untested = all(root, 'input[type="checkbox"]').find((one) => read(one.closest('label')) === words.whatFor.untestedSwitch) as HTMLInputElement;
    expect(untested.checked).toBe(true);
    untested.click();
    expect(chosen.at(-1)?.untested).toBe(false);
    // Off until the person turns it on, and then nothing of the kind is sent.
    const { root: plain, sent: plainSent } = card(['workloads'], ['plan']);
    const off = all(plain, 'input[type="checkbox"]').find((one) => read(one.closest('label')) === words.whatFor.untestedSwitch) as HTMLInputElement;
    expect(off.checked).toBe(false);
    expect((plain.querySelector('#what-for-hub') as HTMLInputElement).value).toBe('');
    button(plain, words.whatFor.plan)?.click();
    await settled(() => expect(plainSent.length).toBe(1));
    expect(plainSent[0]?.body).toEqual({ kind: 'setup', intent: 'balanced', workload: 'chat' });
  });

  it('asks the judged catalogue with the intent and the slot, and draws its answer', async () => {
    const { root, asked } = card(['catalog_models'], []);
    await settled(() => expect(asked).toContain('/fire/v1/catalog/models?slot=text&intent=balanced'));
    await settled(() => expect(read(root.querySelector('.judged'))).toContain(words.judged.ranked({ n: String(recorded<{ ranked: unknown[] }>('edge-planned', 'judged-balanced').ranked.length) })));
  });
});
