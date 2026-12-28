// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The page, drawn from what a real `fire serve` sent (spec F13, A-F13-5, A-F13-6): each part
// with its recorded document, and with each way a request really ended.

import { describe, expect, it } from 'vitest';

import { get, type Fetch, type Outcome } from '../shared/api/client';
import type {
  BrainList,
  Catalog,
  KbStatus,
  MachineProfile,
  Plan,
  RunJournal,
  RunList,
  RunRecord,
  Status,
  Untested
} from '../shared/api/fire-v1.gen';
import { vocabulary } from '../shared/api/vocabulary.gen';
import { count, figure, size } from '../shared/format';
import { all, draw, read } from '../test/dom';
import { document as recorded, replay } from '../test/recordings';
import { BrainsSection } from './sections/Brains';
import { CatalogueSection } from './sections/Catalogue';
import { KnowledgeSection } from './sections/Knowledge';
import { MachineSection } from './sections/Machine';
import { JudgedSection } from './sections/Judged';
import { EstimateShown } from './sections/Plan';
import { RunsSection } from './sections/Runs';
import { StatusSection } from './sections/Status';
import { StreamSection } from './sections/Stream';
import { words } from '../i18n/locale';

/** Reads one route out of a set, through the real client. */
const from = (set: string): Fetch => replay(set);

describe('this Fire', () => {
  it('shows what the status document says, the channel with the meaning the server gives it', async () => {
    const status = recorded<Status>('edge-synced', 'status');
    const root = draw(() => <StatusSection status={{ kind: 'document', document: status }} />);
    const text = read(root);
    expect(text).toContain(status.version);
    expect(text).toContain(status.commit);
    expect(text).toContain(status.target);
    expect(text).toContain(status.machine_id);
    expect(text).toContain('edge — Built from develop.');
    expect(text).toContain('new — Nothing has been set up.');
    expect(text).toContain(words.fire.readOnly);
    expect(text).toContain(status.api_features.join(', '));
    expect(await get('/fire/v1/status', {}, { fetch: from('edge-synced') })).toEqual({ kind: 'document', document: status });
  });

  it('says it is reading until an answer is there', () => {
    expect(read(draw(() => <StatusSection status={undefined} />))).toContain('Reading…');
  });
});

describe('this machine', () => {
  const machine = (): MachineProfile => recorded<MachineProfile>('edge-synced', 'machine');

  it('shows the facts of the recorded profile, each number with its unit', () => {
    const profile = machine();
    const root = draw(() => <MachineSection machine={{ kind: 'document', document: profile }} />);
    const text = read(root);
    expect(text).toContain(profile.cpu.model ?? 'never');
    expect(text).toContain(`${String(profile.cpu.cores.logical)} logical`);
    expect(text).toContain(`Installed ${size(profile.memory.total_bytes)}`);
    expect(text).toContain(`Free when it was read ${size(profile.memory.available_bytes ?? -1)}`);
    for (const volume of profile.storage) expect(text).toContain(volume.mount);
    for (const warning of profile.warnings) expect(text).toContain(warning.code);
    expect(text).toContain(words.machine.unknown({ n: String(profile.unknown.length) }));
    // The exact count of bytes stays in the element.
    expect(root.querySelector(`data[value="${String(profile.memory.total_bytes)}"]`)).not.toBeNull();
  });

  it('lists the graphics processors, the engines and the stores in the order the server gave them', () => {
    const profile = machine();
    const root = draw(() => <MachineSection machine={{ kind: 'document', document: profile }} />);
    const headings = all(root, '.cards h4').map(read);
    expect(headings).toEqual([
      ...profile.gpus.map((gpu) => gpu.name ?? 'not reported'),
      ...profile.storage.map((volume) => volume.mount),
      ...profile.engines.map((engine) => engine.label ?? engine.id),
      ...profile.model_stores.map((store) => store.label ?? store.kind)
    ]);
  });

  it('says that the server does not give the hardware class, and does not work one out', () => {
    const profile = machine();
    expect(profile.summary ?? null).toBeNull();
    const root = draw(() => <MachineSection machine={{ kind: 'document', document: profile }} />);
    expect(read(root)).toContain('This server does not say which hardware class the machine falls in.');
    expect(read(root)).not.toContain(words.machine.class + ' ');
  });

  it('draws the class and the usable memory when the document carries its summary', () => {
    // The shape is the contract's own; no server fills it in today (spec F13, §6.4).
    const profile: MachineProfile = {
      ...machine(),
      summary: {
        hardware_class: 'family.tier',
        tags: ['one', 'two'],
        best_device_id: 'cpu',
        gpu_count: 0,
        gpu_vendors: [],
        usable_model_memory_gib: {
          best_gpu: { now: null, nominal: null },
          cpu_ram: { now: 7.5, nominal: 9.25 },
          unified: { now: null, nominal: null }
        },
        usable_backends: ['a'],
        blocked_backends: [{ backend: 'b', reason: 'the reason the rules give' }],
        warnings: [],
        derived_with: { kb_release: 45, rules_version: '2' }
      }
    };
    const text = read(draw(() => <MachineSection machine={{ kind: 'document', document: profile }} />));
    expect(text).toContain('Class family.tier');
    expect(text).toContain('7.5 GiB in main memory');
    expect(text).toContain('not reported on the best graphics processor');
    expect(text).toContain('b: the reason the rules give');
    expect(text).not.toContain('This server does not say which hardware class');
  });
});

describe('the knowledge base', () => {
  it('shows the release in use, with its standing in the words of the server', async () => {
    const kb = recorded<KbStatus>('edge-synced', 'kb');
    const outcome = await get('/fire/v1/kb', {}, { fetch: from('edge-synced') });
    const text = read(draw(() => <KnowledgeSection kb={outcome} status={undefined} />));
    expect(text).toContain(`Release in use ${String(kb.release)}`);
    expect(text).toContain('fresh — A release is in use and has not expired.');
    expect(text).toContain(`How its signatures were trusted ${kb.trust ?? ''}`);
    expect(text).toContain((kb.source_commit ?? '').slice(0, 12));
    for (const [name, held] of Object.entries(kb.counts)) expect(text).toContain(`${count(held)} ${name}`);
  });

  it("is empty, in the server's own sentence, when nothing was synced", async () => {
    const outcome = await get('/fire/v1/kb', {}, { fetch: from('edge-empty') });
    const status = await get('/fire/v1/status', {}, { fetch: from('edge-empty') });
    const root = draw(() => <KnowledgeSection kb={outcome} status={status} />);
    const text = read(root);
    expect(text).toContain(words.knowledge.empty);
    expect(text).toContain('Fire says: no knowledge base has been synced yet: run fire kb sync');
    expect(text).toContain('Code kb_not_synced');
    expect(text).toContain('HTTP status 409');
    // The command inside the server's sentence is marked as one.
    expect(all(root, '.notice q code').map(read)).toEqual(['fire kb sync']);
    // The channel this Fire was built for stands beside the answer.
    expect(text).toContain('This Fire was built for the release channel: edge');
  });

  it('shows the channel of a build for another channel beside what its server says', async () => {
    const outcome = await get('/fire/v1/kb', {}, { fetch: from('beta-empty') });
    const status = await get('/fire/v1/status', {}, { fetch: from('beta-empty') });
    expect(status.kind === 'document' && status.document.channel).toBe('beta');
    const text = read(draw(() => <KnowledgeSection kb={outcome} status={status} />));
    expect(text).toContain('This Fire was built for the release channel: beta — Built from stage.');
    // Whatever that server says, it is shown as it said it.
    const said = recorded<{ error: { code: string; message: string } }>('beta-empty', 'kb').error;
    expect(text).toContain(`Code ${said.code}`);
    expect(text).toContain(said.message.replaceAll('`', ''));
  });
});

describe('the brains', () => {
  it("shows every brain in the server's order, with the server's judgement of this machine", () => {
    const list = recorded<BrainList>('edge-synced', 'brain');
    const root = draw(() => <BrainsSection brains={{ kind: 'document', document: list }} />);
    expect(all(root, '.cards > li > h3').map(read)).toEqual(list.brains.map((brain) => brain.title));
    expect(all(root, '.verdict').map(read)).toEqual(
      list.brains.map((brain) =>
        brain.meets_minimum === true ? words.brains.meets : brain.meets_minimum === false ? words.brains.below : words.brains.unchecked
      )
    );
    // The recording holds judged brains; a brain the server could not check is drawn as such
    // (made here from the recording, not recorded: the probe of today reads every fact the
    // brains' minimums need).
    expect(list.brains.some((brain) => brain.meets_minimum === true)).toBe(true);
    const unchecked = { ...list, brains: list.brains.map((brain, index) => (index === 0 ? { ...brain, meets_minimum: undefined } : brain)) };
    const drawn = draw(() => <BrainsSection brains={{ kind: 'document', document: unchecked }} />);
    expect(all(drawn, '.verdict').map(read)[0]).toBe(words.brains.unchecked);
    expect(read(root)).toContain(list.source);
    expect(read(root)).toContain("none — No model at all: every decision takes the knowledge base's default.");
  });

  it('is empty, with what the server says, when nothing was synced', async () => {
    const outcome = await get('/fire/v1/brain', {}, { fetch: from('edge-empty') });
    const text = read(draw(() => <BrainsSection brains={outcome} />));
    expect(text).toContain(words.brains.empty);
    expect(text).toContain(recorded<{ error: { message: string } }>('edge-empty', 'brain').error.message.replaceAll('`', ''));
  });
});

describe('the catalogue', () => {
  it("shows every model in the server's order, each file with its size", () => {
    const catalogue = recorded<Catalog>('edge-synced', 'catalog');
    const root = draw(() => <CatalogueSection catalogue={{ kind: 'document', document: catalogue }} />);
    expect(all(root, '.entries > li summary .title').map(read)).toEqual(catalogue.entries.map((entry) => entry.model.title));
    expect(all(root, '.entries > li summary .id').map(read)).toEqual(catalogue.entries.map((entry) => entry.model.id));
    const files = catalogue.entries.flatMap((entry) => entry.artifacts);
    expect(all(root, '.entries .cards h4').map(read)).toEqual(files.map((file) => file.artifact));
    const text = read(root);
    for (const file of files) {
      if (typeof file.bytes === 'number') expect(text).toContain(size(file.bytes));
    }
    expect(text).toContain(words.catalogue.count({ n: String(catalogue.entries.length) }));
    expect(text).toContain(catalogue.entries[0]?.model.brief ?? 'never');
  });

  it('says that the list is not judged for this machine', () => {
    const catalogue = recorded<Catalog>('edge-synced', 'catalog');
    const root = draw(() => <CatalogueSection catalogue={{ kind: 'document', document: catalogue }} />);
    expect(read(root)).toContain('This list is not judged for this machine');
  });

  it('draws an address a document carries as text, never as a link', () => {
    const catalogue = recorded<Catalog>('edge-synced', 'catalog');
    expect(catalogue.entries.some((entry) => typeof entry.model.licence.url === 'string')).toBe(true);
    const root = draw(() => <CatalogueSection catalogue={{ kind: 'document', document: catalogue }} />);
    expect(all(root, 'a')).toEqual([]);
  });

  // Spec F12 D-F12-144, F13 D-F13-99: a candidate a person took comes after the curated entries
  // with `untested` on its file, and is drawn as the review draws one; no curated entry is.
  it('draws a taken candidate as not yet tested, with where it is from, and no curated one so', () => {
    const catalogue = structuredClone(recorded<Catalog>('edge-synced', 'catalog'));
    const curated = catalogue.entries.length;
    const first = catalogue.entries[0];
    expect(first).toBeDefined();
    const untested: Untested = {
      repo: 'example-owner/example-model-GGUF',
      revision: '0123456789abcdef0123456789abcdef01234567',
      file: 'example-model-Q4_K_M.gguf',
      bytes: 4_683_074_048,
      sha256: 'ab'.repeat(32),
      popularity: 7,
      gated: false,
      read: '2026-11-19',
      licence: { tag: 'apache-2.0', spdx: 'Apache-2.0', commercial: 'yes', class: 'permissive', restricted: 'none' }
    };
    const taken = structuredClone(first!);
    taken.model.id = 'model.untested.example-owner-example-model-gguf.abababab';
    taken.artifacts = taken.artifacts.slice(0, 1).map((file) => ({ ...file, untested }));
    catalogue.entries.push(taken);
    const root = draw(() => <CatalogueSection catalogue={{ kind: 'document', document: catalogue }} />);
    const entries = all(root, '.entries > li');
    expect(entries).toHaveLength(curated + 1);
    const last = entries[curated];
    expect(read(last?.querySelector('summary .title'))).toBe(words.candidate.untested.notYetTested);
    const block = last?.querySelector('.notice[data-kind="untested"]');
    for (const said of [untested.repo, untested.revision, untested.file, untested.sha256]) {
      expect(read(block)).toContain(said);
    }
    for (const entry of entries.slice(0, curated)) {
      expect(read(entry)).not.toContain(words.candidate.untested.notYetTested);
      expect(entry.querySelector('.notice[data-kind="untested"]')).toBeNull();
    }
  });
});

describe('the pickers, on a server that does not serve the judged catalogue', () => {
  const nothing = (): void => undefined;

  it("offer the five intents in the server's order, cannot be used, and say why", () => {
    const catalogue = recorded<Catalog>('edge-planned', 'catalog');
    const root = draw(() => (
      <JudgedSection
        served={false}
        catalogue={{ kind: 'document', document: catalogue }}
        slot="text"
        intent="balanced"
        model={undefined}
        onSlot={nothing}
        onIntent={nothing}
        onModel={nothing}
        ranking={undefined}
      />
    ));
    const radios = all(root, 'input[type=radio]') as HTMLInputElement[];
    expect(radios.map((radio) => radio.value)).toEqual(vocabulary.Intent.map((entry) => entry.word));
    expect(radios.filter((radio) => radio.checked).map((radio) => radio.value)).toEqual(['balanced']);
    const fieldset = root.querySelector('fieldset');
    expect(fieldset?.hasAttribute('disabled')).toBe(true);
    expect(fieldset?.querySelector('legend')?.textContent).toBe(words.judged.intentLegend);
    for (const select of all(root, 'select')) {
      expect(select.hasAttribute('disabled')).toBe(true);
      expect(root.querySelector(`label[for="${select.id}"]`)).not.toBeNull();
    }
    expect(read(root)).toContain('This Fire does not serve the catalogue judged for this machine');
    expect(read(root)).toContain('this page does not rank anything itself');
    // Every intent carries the server's sentence for it.
    for (const entry of vocabulary.Intent) expect(read(root)).toContain(`${entry.word} — ${entry.means}`);
  });

  it('say nothing about what the server serves while that is not known', () => {
    const root = draw(() => (
      <JudgedSection
        served={undefined}
        catalogue={undefined}
        slot={undefined}
        intent={undefined}
        model={undefined}
        onSlot={nothing}
        onIntent={nothing}
        onModel={nothing}
        ranking={undefined}
      />
    ));
    expect((all(root, 'input[type=radio]') as HTMLInputElement[]).filter((radio) => radio.checked)).toEqual([]);
    expect(read(root)).not.toContain('does not serve');
    expect(read(root.querySelector('#pickers-model'))).toBe(words.judged.modelNone);
  });
});

describe('the runs and a plan', () => {
  const runs = (): RunList => recorded<RunList>('edge-planned', 'runs');
  const doc = <T,>(document: T): Outcome<T> => ({ kind: 'document', document });

  function open(n: number): HTMLElement {
    const list = runs();
    const run = recorded<RunRecord>('edge-planned', `run-${String(n)}`);
    return draw(() => (
      <RunsSection
        runs={doc(list)}
        openRun={run.run_id}
        onOpen={() => undefined}
        run={doc(run)}
        plan={doc(recorded<Plan>('edge-planned', `run-${String(n)}.plan`))}
        review={undefined}
        journal={doc(recorded<RunJournal>('edge-planned', `run-${String(n)}.journal`))}
      />
    ));
  }

  it("lists the runs in the server's order and says which is open, in words", () => {
    const list = runs();
    expect(list.runs.length).toBe(8);
    const root = open(1);
    const buttons = all(root, '.runs button');
    expect(buttons.map((button) => read(button.querySelector('.run-id')))).toEqual(list.runs.map((run) => run.run_id));
    expect(buttons.map((button) => button.getAttribute('aria-pressed'))).toEqual(list.runs.map((_run, index) => String(index === 0)));
    expect(buttons.map((button) => read(button.querySelector('.run-open')))).toEqual(
      list.runs.map((_run, index) => (index === 0 ? words.runs.isOpen : words.runs.open))
    );
    expect(buttons.every((button) => button.getAttribute('type') === 'button')).toBe(true);
  });

  it('opens the run a person picks', () => {
    const list = runs();
    const picked: string[] = [];
    const root = draw(() => (
      <RunsSection runs={doc(list)} openRun={undefined} onOpen={(id) => picked.push(id)} run={undefined} plan={undefined} journal={undefined} />
    ));
    (all(root, '.runs button')[2] as HTMLButtonElement).click();
    expect(picked).toEqual([list.runs[2]?.run_id]);
  });

  it('draws the recorded plan in outline: the choice, where its memory goes, the totals, and that nobody approved it', () => {
    const plan = recorded<Plan>('edge-planned', 'run-3.plan');
    const slot = plan.slots[0];
    if (slot === undefined) throw new Error('the recorded plan has no slot');
    const text = read(open(3));
    expect(text).toContain(`Model ${slot.model}`);
    expect(text).toContain(`File ${slot.artifact}`);
    expect(text).toContain(`Engine ${slot.engine}`);
    expect(text).toContain(`Context that would be served ${count(slot.context ?? -1)} tokens`);
    const ram = slot.placement['ram'];
    expect(text).toContain(`main memory: ${size(ram?.weights_bytes ?? -1)} weights, ${size(ram?.kv_bytes ?? -1)} context cache`);
    expect(text).toContain("default — The knowledge base's deterministic default.");
    expect(text).toContain(`Why ${slot.why}`);
    expect(text).toContain(`Estimated download ${size(plan.totals.download_bytes)}`);
    expect(text).toContain(`On disk afterwards ${size(plan.totals.disk_bytes)}`);
    expect(text).toContain(words.plan.notApproved);
    expect(text).toContain(`balanced — ${vocabulary.Intent.find((entry) => entry.word === 'balanced')?.means ?? ''}`);
    expect(text).toContain(`Made from knowledge-base release ${String(plan.kb_release)}`);
  });

  it('puts what an estimate rests on before its figures, and does not dress one figure up as a range', () => {
    const plan = recorded<Plan>('edge-planned', 'run-1.plan');
    const estimate = plan.slots[0]?.estimate;
    const range = estimate?.['tg_tps'] as [number, number];
    expect(estimate?.level).toBe('prior');
    expect(range[0]).toBe(range[1]);
    const root = open(1);
    const shown = root.querySelector('.estimate');
    expect(shown?.getAttribute('data-level')).toBe('prior');
    const evidence = shown?.querySelector('.evidence');
    const figures = shown?.querySelector('dl');
    expect(read(evidence ?? null)).toBe(
      "What the figures rest on: prior — From the knowledge base's priors and the probe's measurements."
    );
    // The evidence comes first in the page, not after the number.
    expect((evidence?.compareDocumentPosition(figures as Node) ?? 0) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(read(figures ?? null)).toContain(
      `Generation speed ${figure(range[0])} tokens per second. The two ends of the range are the same figure.`
    );
    expect(read(figures ?? null)).not.toContain(' to ');
  });

  it('says what the outline does not hold, and that a plan without steps has nothing to carry out', () => {
    const text = read(open(1));
    expect(text).toContain('This run has no review the server can give, so this is its plan in outline.');
    expect(text).toContain('This page does not work them out.');
    expect(text).toContain(words.plan.noSteps);
    expect(text).toContain(words.plan.totalsCaveat);
  });

  it('says that a plan decides no slot, what the run asked for, and that the outline does not say why', () => {
    const plan = recorded<Plan>('edge-planned', 'run-4.plan');
    expect(plan.slots).toEqual([]);
    const text = read(open(4));
    expect(text).toContain('This plan decides no slot.');
    expect(text).toContain('The run asked for: text.');
    expect(text).toContain('The outline does not say why.');
    expect(text).toContain('smarter — Leaning towards capability.');
  });

  it('shows a pick as the user\'s, from the recorded run', () => {
    const run = recorded<RunRecord>('edge-planned', 'run-7');
    const text = read(open(7));
    expect(text).toContain('user — The user picked it.');
    expect(text).toContain(`Times the plan was replaced ${String(run.plan_revision)}`);
  });

  it('shows the newest journal records with how many the journal holds', () => {
    const journal = recorded<RunJournal>('edge-planned', 'run-1.journal');
    const root = open(1);
    expect(read(root)).toContain(words.journal.showing({ shown: String(journal.records.length), total: String(journal.total) }));
    expect(all(root, '.journal > li').length).toBe(journal.records.length);
    const noted = journal.records.find((record) => typeof record.message === 'string');
    expect(read(root)).toContain(noted?.message ?? 'never');
  });

  it("says a run has no plan yet, around the server's own answer", async () => {
    const list = runs();
    const none = await get('/fire/v1/runs/{run_id}/plan', { run_id: 'run_00000000000000000000000000' }, { fetch: from('edge-empty') });
    expect(none.kind).toBe('refused');
    const root = draw(() => (
      <RunsSection runs={doc(list)} openRun={list.runs[0]?.run_id} onOpen={() => undefined} run={undefined} plan={none} journal={undefined} />
    ));
    expect(read(root)).toContain(words.plan.none);
    expect(read(root)).toContain('Fire says: there is no such path');
    expect(read(root)).toContain('Code not_found');
  });

  it('says there is no run yet, and what makes one', async () => {
    const outcome = await get('/fire/v1/runs', {}, { fetch: from('edge-synced') });
    const root = draw(() => (
      <RunsSection runs={outcome} openRun={undefined} onOpen={() => undefined} run={undefined} plan={undefined} journal={undefined} />
    ));
    expect(read(root)).toContain('There is no run yet. fire plan --intent balanced in a terminal makes one');
    expect(all(root, '.runs')).toEqual([]);
  });
});

describe('an estimate', () => {
  it('shows a figure it has no description for as it was named, and says so', () => {
    // No server sends such a figure today; the shape is the contract's "anything else".
    const root = draw(() => <EstimateShown estimate={{ level: 'measured', tg_tps: [10.25, 14], seconds_per_image: 3 }} />);
    const text = read(root);
    expect(text).toContain('measured — From a benchmark of this exact model file on this machine or the same device.');
    expect(text).toContain('Generation speed 10.3 to 14 tokens per second');
    expect(text).toContain(`seconds_per_image 3 ${words.plan.undescribed}`);
  });

  it('draws a level this page does not know as the word it is', () => {
    const odd = { level: 'guessed' } as unknown as Plan['slots'][number]['estimate'];
    const text = read(draw(() => <EstimateShown estimate={odd} />));
    expect(text).toContain('guessed — This page has no description for this word.');
    expect(text).toContain(words.plan.noFigures);
  });
});

describe("the run's events of M5 (spec F13, D-F13-25, D-F13-41; F09 `AR-F09-25`)", () => {
  const RUN = 'run_01M7GRTF7HQN2S8PFBCACN05YB';
  const of = (data: Record<string, unknown>, seq: number): { event: string; id: string; data: string } => ({
    event: String(data['type']),
    id: String(seq),
    data: JSON.stringify({ run_id: RUN, seq, at: '2026-11-16T10:00:00Z', ...data })
  });

  it('says each in a sentence from its typed fields: the prompt and where it is, a download, a restart and what ends it, an approval', () => {
    const root = draw(() => (
      <StreamSection
        state={{ kind: 'connecting' }}
        events={[
          of({ type: 'approved', max_class: 'S3', consent: ['licence', 'large_download'] }, 1),
          of({ type: 'elevation_requested', n: 2, prompt: 'terminal' }, 2),
          of({ type: 'progress', n: 5, done: 1_288_490_189, total: 5_046_586_573 }, 3),
          of({ type: 'waiting_reboot', n: 7, hook: 'set', until: 'sign_in' }, 4)
        ]}
      />
    ));
    const lines = all(root, '.events > li').map((item) => read(item));
    expect(lines).toHaveLength(4);
    expect(lines[0]).toContain(words.events.approved({ grant: 'S3' }));
    expect(lines[0]).toContain('licence, large_download');
    expect(lines[1]).toContain(words.events.elevation({ n: '2' }));
    expect(lines[1]).toContain('terminal — ');
    expect(lines[2]).toContain(words.events.progress({ n: '5', done: '1.20 GiB', total: '4.70 GiB' }));
    expect(lines[3]).toContain(words.events.waitingReboot({ n: '7' }));
    expect(lines[3]).toContain('set — ');
    expect(lines[3]).toContain('sign_in — ');
    expect(read(root)).not.toContain(words.stream.unknownEvent);
  });
});

describe('the live connection', () => {
  it('says the stream is open, with what hello said', () => {
    const root = draw(() => (
      <StreamSection
        state={{ kind: 'open', hello: { api_version: 'v1', heartbeat_s: 15, lifetime_s: 900 }, openedAt: 0, lastSignAt: 0 }}
        events={[]}
      />
    ));
    expect(read(root)).toContain(words.stream.open);
    expect(read(root)).toContain(`${words.stream.heartbeat} 15`);
    expect(read(root)).toContain(`${words.stream.lifetime} 900`);
    expect(read(root)).toContain(words.stream.noEvents);
    expect(root.querySelector('[aria-live="polite"]')).not.toBeNull();
  });

  it('says Fire is not answering, who said so, and when it tries again', () => {
    const root = draw(() => (
      <StreamSection
        state={{
          kind: 'waiting',
          why: 'unreachable',
          saidBy: 'forwarder',
          reason: 'SERVER_NOT_REACHABLE',
          message: 'Fire is not answering on this machine. `fire serve` starts it.',
          refusal: null,
          againInMs: 5_000
        }}
        events={[]}
      />
    ));
    expect(read(root)).toContain('Fire is not answering.');
    expect(read(root)).toContain('The development forwarder says: Fire is not answering on this machine. fire serve starts it.');
    expect(read(root)).toContain(words.stream.again({ seconds: '5' }));
  });

  it("shows an event it does not know as it was sent, and says it does not know it", () => {
    const data = '{"seq":3,"speed":0.10000000000000001}';
    const root = draw(() => (
      <StreamSection state={{ kind: 'connecting' }} events={[{ event: 'state_entered', id: '4', data }]} />
    ));
    expect(read(root)).toContain('Event state_entered, Number 4');
    expect(read(root)).toContain(words.stream.unknownEvent);
    // The text the server wrote, digit for digit: nothing is parsed and printed again.
    expect(root.querySelector('pre')?.textContent).toBe(data);
  });
});

// The whole page is src/setup/view.test.tsx: the M2 tests of it, carried to the steps of M5.
