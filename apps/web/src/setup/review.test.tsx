// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The plan as the command prints it, the catalogue judged for this machine, the class, a brain's
// minimum and a run's events — each drawn from what a real `fire serve` sent (spec F13,
// D-F13-22 to D-F13-26).

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { get, type Fetch, type Outcome } from '../shared/api/client';
import type {
  ActionPreview,
  Alternate,
  BrainList,
  HardwareClass,
  MachineProfile,
  Ranking,
  Review,
  Untested
} from '../shared/api/fire-v1.gen';
import { FrameDecoder, type StreamEvent } from '../shared/api/stream';
import { count, figure, size } from '../shared/format';
import { all, draw, read } from '../test/dom';
import { bytes, document as recorded, replay, response } from '../test/recordings';
import { BrainsSection } from './sections/Brains';
import { CandidateShown, filteredCandidate, rankedCandidate } from './sections/Candidate';
import { JudgedSection } from './sections/Judged';
import { MachineSection } from './sections/Machine';
import { TotalsShown } from './sections/Plan';
import { ReviewShown } from './sections/Review';
import { StreamSection } from './sections/Stream';
import { words } from '../i18n/locale';

const doc = <T,>(document: T): Outcome<T> => ({ kind: 'document', document });
const review = (n: number): Review => recorded<Review>('edge-planned', `run-${String(n)}.review`);
const judged = (intent: string): Ranking => recorded<Ranking>('edge-planned', `judged-${intent}`);

/** What the recorded runs asked for, in the order they were made. */
const INTENTS = ['fastest', 'faster', 'balanced', 'smarter', 'smartest'] as const;

describe('a review that planned', () => {
  it('is what was recorded: the five intents, four of which this machine meets', () => {
    expect(INTENTS.map((_intent, index) => review(index + 1).intent)).toEqual([...INTENTS]);
    expect(INTENTS.map((_intent, index) => review(index + 1).outcome)).toEqual([
      'planned',
      'planned',
      'planned',
      'plan_incomplete',
      'planned'
    ]);
  });

  it.each([1, 2, 3])('shows the choice of run %i as the command prints it: file, context, memory, and why', (n) => {
    const one = review(n);
    const chosen = one.slots[0]?.chosen;
    if (chosen === undefined || chosen === null) throw new Error('the recorded review chose nothing');
    const device = chosen.memory.devices[0];
    if (device === undefined) throw new Error('the recorded memory plan names no device');
    const text = read(draw(() => <ReviewShown review={one} />));
    expect(text).toContain('planned — Every slot has a choice.');
    expect(text).toContain(`File ${chosen.candidate.artifact}`);
    expect(text).toContain(`Quantisation ${chosen.candidate.quant ?? ''}, ${figure(chosen.candidate.bpw ?? 0)} bits per weight`);
    expect(text).toContain(`Size of the file ${size(chosen.candidate.weights_bytes ?? 0)}`);
    expect(text).toContain(
      `Context ${count(chosen.memory.context ?? 0)} tokens would be served; the model was made for ${count(chosen.memory.context_native ?? 0)}`
    );
    expect(text).toContain(
      `main memory: ${size(device.planned_bytes)} planned of ${size(device.budget_bytes)} usable, ${size(device.headroom_bytes)} kept free, ${size(device.spare_bytes)} to spare.`
    );
    expect(text).toContain(`Chosen by default — The knowledge base's deterministic default.`);
    expect(text).toContain(chosen.why.replaceAll('`', ''));
    expect(text).toContain(`Hardware class it was made for ${one.hardware_class ?? ''}`);
    expect(text).toContain(words.plan.notApproved);
  });

  it('never shows a speed as a bare number: what it rests on comes first, in the words of the document', () => {
    const chosen = review(3).slots[0]?.chosen;
    const basis = chosen?.speed?.basis[0];
    expect(chosen?.speed?.level).toBe('prior');
    expect(basis?.basis).toBe('proposal');
    expect(basis?.prior_rows).toBe(0);
    expect(chosen?.speed?.tg_tps.low).toBe(chosen?.speed?.tg_tps.high);

    const root = draw(() => <ReviewShown review={review(3)} />);
    const estimate = root.querySelector('.slot > .facts .estimate');
    expect(estimate?.getAttribute('data-level')).toBe('prior');
    const [evidence, rests, number] = [estimate?.querySelector('.evidence'), estimate?.querySelector('.basis'), estimate?.querySelector('.figure')];
    expect(read(evidence)).toBe("What the figure rests on: prior — From the knowledge base's priors and the probe's measurements.");
    expect(read(rests)).toContain('main memory: proposal — No measurement stands behind it.');
    expect(read(rests)).toContain('Measured rows behind it: 0.');
    expect(read(rests)).toContain('The prior states no range.');
    expect(read(rests)).toContain(`Prior ${basis?.prior ?? ''}`);
    // The evidence and the basis stand before the figure in the page.
    expect((evidence?.compareDocumentPosition(number as Node) ?? 0) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect((rests?.compareDocumentPosition(number as Node) ?? 0) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(read(number)).toContain(`About ${figure(chosen?.speed?.tg_tps.mid ?? 0)} tokens per second.`);
    expect(read(number)).toContain('The two ends of the estimate are this one figure, so it says nothing about how sure it is.');
    // And the summary line of a candidate carries no speed at all.
    for (const summary of all(root, '.candidate summary')) expect(read(summary)).not.toContain('tokens per second');
  });

  it('keeps the notes beside the candidate they are about, as part of the answer', () => {
    const chosen = review(3).slots[0]?.chosen;
    const root = draw(() => <ReviewShown review={review(3)} />);
    const text = read(root.querySelector('.slot'));
    expect(text).toContain(words.candidate.notesIntro);
    for (const note of chosen?.notes ?? []) {
      expect(text).toContain(note.code);
      expect(text).toContain(note.detail.replaceAll('`', ''));
    }
    expect((chosen?.notes ?? []).map((note) => note.code)).toContain('PRIOR_IS_A_PROPOSAL');
    for (const problem of review(3).slots[0]?.problems ?? []) expect(text).toContain(problem.detail.replaceAll('`', ''));
  });

  it("lists the other candidates in the document's order and those kept out with every reason", () => {
    const slot = review(3).slots[0];
    if (slot === undefined) throw new Error('the recorded review has no slot');
    const root = draw(() => <ReviewShown review={review(3)} />);
    const lists = all(root, '.slot > details');
    expect(read(lists[0]?.querySelector('summary'))).toBe(words.review.others({ n: String(slot.others.length) }));
    expect(read(lists[1]?.querySelector('summary'))).toBe(words.review.keptOut({ n: String(slot.kept_out.length) }));
    expect(all(lists[0] as Element, '.candidate').length).toBe(slot.others.length);
    expect(all(lists[0] as Element, '.candidate .rank').map(read)).toEqual(slot.others.map((one) => `${String(one.rank)}.`));
    expect(all(lists[1] as Element, '.candidate').length).toBe(slot.kept_out.length);
    const keptOut = read(lists[1]);
    for (const one of slot.kept_out) {
      for (const reason of one.reasons) expect(keptOut).toContain(reason.detail.replaceAll('`', ''));
    }
    // A candidate nothing was estimated for says so, rather than showing nothing.
    expect(slot.kept_out.some((one) => one.speed === undefined || one.speed === null)).toBe(true);
    expect(keptOut).toContain(words.candidate.noSpeed);
  });

  it('shows the download with its size, its licence, where from, and that it asks for consent', () => {
    const download = review(3).downloads[0];
    if (download === undefined) throw new Error('the recorded review downloads nothing');
    expect(download.disk?.large_download).toBe(true);
    const text = read(draw(() => <ReviewShown review={review(3)} />));
    expect(text).toContain(`Size ${size(download.bytes)}`);
    expect(text).toContain(`Licence ${download.licence ?? ''}`);
    expect(text).toContain(`From ${download.hosts.join(', ')}`);
    expect(text).toContain(`Asks for consent ${words.review.largeDownload}`);
    expect(text).toContain(words.review.downloadsIntro);
  });

  it('says that no step is listed, and why, in the note the review carries', () => {
    const one = review(3);
    expect(one.steps).toEqual([]);
    const text = read(draw(() => <ReviewShown review={one} />));
    expect(text).toContain(`${words.plan.steps} ${words.review.noSteps}`);
    const note = one.notes.find((each) => each.code === 'no_recipe_for_engine');
    expect(text).toContain(note?.detail ?? 'never');
  });

  it('says that an earlier review lists no action, and does not show an empty list as a plan', () => {
    const one = review(3);
    expect(one.actions).toBeUndefined();
    expect(one.plan.actions_sha256 ?? null).toBeNull();
    const text = read(draw(() => <ReviewShown review={one} />));
    expect(text).toContain(`${words.review.actions} ${words.review.actionsIntro} ${words.review.noActions}`);
    expect(text).not.toContain(words.review.actionsDigest);
  });

  it('lists the actions of a plan made of them, in order, with the digest the plan records', () => {
    // A review written by `fire plan`, byte for byte: see apps/web/testdata/README.md.
    const made = JSON.parse(
      readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/first-path.review.json'), 'utf8')
    ) as Review;
    const actions = made.actions ?? [];
    expect(actions.map((action) => action.n)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
    const text = read(draw(() => <ReviewShown review={made} />));
    expect(text).not.toContain(words.review.noActions);
    for (const action of actions) {
      expect(text).toContain(`${words.review.action} ${count(action.n)}`);
    }
    // The first fetches the engine's archive, and says of what and how large; a later one starts a
    // program, and says which and with how many arguments, never the arguments themselves.
    const first = actions[0];
    const fetched = first?.downloads[0];
    if (first === undefined || fetched === undefined) throw new Error('the first action downloads nothing');
    expect(text).toContain(`${fetched.artifact}, ${size(fetched.bytes)}`);
    const started = actions.find((action) => action.launches !== undefined && action.launches !== null);
    const program = started?.launches;
    if (program === undefined || program === null) throw new Error('no action starts a program');
    expect(text).toContain(`${program.bin}, ${count(program.args.length)} ${words.review.actionArguments}`);
    const digest = made.plan.actions_sha256;
    expect(digest).toMatch(/^[0-9a-f]{64}$/);
    expect(text).toContain(`${words.review.actionsDigest} ${digest ?? ''}`);
  });

  it('says the time and the restarts are not estimated, where the review says so and the totals leave them out', () => {
    const one = review(3);
    const note = one.notes.find((each) => each.code === 'time_not_estimated');
    expect(note).toBeDefined();
    // The recorded server leaves a figure nobody estimated out of the totals.
    expect(one.totals.minutes ?? null).toBeNull();
    const text = read(draw(() => <ReviewShown review={one} />));
    expect(text).toContain('Restarts not estimated');
    expect(text).toContain('Time not estimated');
    expect(text).not.toContain('0 minutes');
    expect(text).toContain(`Estimated download ${size(one.totals.download_bytes)}`);
    expect(text).toContain(words.plan.reuseFiles);
  });

  it('shows a pick as the choice of the user', () => {
    const one = review(7);
    expect(one.slots[0]?.chosen_by).toBe('user');
    const text = read(draw(() => <ReviewShown review={one} />));
    expect(text).toContain('Chosen by user — The user picked it.');
    expect(text).toContain('user — The choice is handed to the user.');
  });
});

describe('a pick that was not adopted', () => {
  it('says so, with the reason and what was worked out for the model, and shows the plan as it stayed', () => {
    const one = review(8);
    const pick = one.refused_pick;
    if (pick === undefined || pick === null) throw new Error('the recorded review holds no refused pick');
    const root = draw(() => <ReviewShown review={one} />);
    const notice = root.querySelector('.notice[data-kind="refused-pick"]');
    expect(read(notice)).toContain(`${words.review.refusedPick} ${pick.model}`);
    expect(read(notice)).toContain(pick.detail.replaceAll('`', ''));
    // Every file of the picked model, with why it was kept out: what it would do here is answered either way.
    expect(all(notice as Element, '.candidate').length).toBe(pick.kept_out.length + (pick.ranked ? 1 : 0));
    expect(all(notice as Element, '.candidate .title').map(read)).toEqual(pick.kept_out.map((each) => each.candidate.model));
    // The plan itself is the one that stood before the pick.
    expect(one.slots[0]?.chosen_by).toBe('default');
    expect(read(root.querySelector('.slot'))).toContain("Chosen by default — The knowledge base's deterministic default.");
  });
});

describe('totals', () => {
  const totals = review(3).totals;

  it('are drawn as figures when nothing says they were not estimated', () => {
    const text = read(draw(() => <TotalsShown totals={{ ...totals, minutes: [4, 9], reboots: 1 }} />));
    expect(text).toContain('Restarts 1');
    expect(text).toContain('Time 4 to 9 minutes');
  });

  it('show "not estimated" for a figure the document leaves out or sends as nothing, with no note needed', () => {
    // What the contract will send once totals nobody estimated are absent instead of nought.
    const absent = { ...totals, minutes: null, reboots: undefined } as unknown as Review['totals'];
    const text = read(draw(() => <TotalsShown totals={absent} />));
    expect(text).toContain('Restarts not estimated');
    expect(text).toContain('Time not estimated');
    expect(text).toContain(`Estimated download ${size(totals.download_bytes)}`);
  });
});

describe('a review that planned nothing', () => {
  it.each([4])('run %i: says what was asked, the reasons with their counts, and the nearest intent, as the review gives them', (n) => {
    const one = review(n);
    const undecided = one.slots[0]?.undecided;
    if (undecided === undefined || undecided === null) throw new Error('the recorded review is not undecided');
    const asked: string[] = [];
    const root = draw(() => <ReviewShown review={one} onIntent={(intent) => asked.push(intent)} />);
    const text = read(root);
    expect(text).toContain('plan_incomplete — A slot was left undecided: nothing met what was asked for on this machine.');
    for (const sentence of one.explanation ?? []) expect(text).toContain(sentence.replaceAll('`', ''));
    expect((one.explanation ?? []).length).toBeGreaterThan(0);
    const notice = root.querySelector('.notice[data-kind="undecided"]');
    expect(read(notice)).toContain('Nothing was chosen for the text slot.');
    expect(read(notice)).toContain(`Candidates judged: ${String(undecided.candidates)}.`);
    for (const group of undecided.kept_out_for) {
      expect(read(notice)).toContain(`${String(group.candidates)} of ${String(undecided.candidates)}: ${group.code}`);
      expect(read(notice)).toContain(group.example.replaceAll('`', ''));
    }
    expect(undecided.nearest_intent).toBe('balanced');
    expect(read(notice)).toContain('The nearest intent with a candidate here: balanced — The middle.');
    expect(read(notice)).toContain('Fire did not plan for it in your place. fire plan --intent balanced in a terminal makes that plan.');
    // The way out is one press away, and asks for exactly the intent the review named.
    (notice?.querySelector('button') as HTMLButtonElement).click();
    expect(asked).toEqual(['balanced']);
    // Nothing is chosen, nothing is downloaded, and every candidate is listed with its reasons.
    expect(all(root, '.slot > details .candidate').length).toBe(one.slots[0]?.kept_out.length);
    expect(text).toContain(words.review.noDownloads);
  });
});

describe('one candidate, one way', () => {
  it('reads the same in a review and in the catalogue judged for this machine', () => {
    const fromReview = review(3).slots[0]?.others[0];
    const fromRanking = judged('balanced').ranked.find((one) => one.rank === fromReview?.rank);
    if (fromReview === undefined || fromRanking === undefined) throw new Error('the recordings do not hold the same candidate');
    expect(fromRanking.candidate).toEqual(fromReview.candidate);
    const inReview = read(draw(() => <ul><CandidateShown one={rankedCandidate(fromReview)} /></ul>));
    const inRanking = read(draw(() => <ul><CandidateShown one={rankedCandidate(fromRanking)} /></ul>));
    expect(inReview).toBe(inRanking);
    expect(inReview.length).toBeGreaterThan(400);
  });

  it('agrees to the last digit between the review and the ranking, both made from the saved profile', () => {
    const chosen = review(3).slots[0]?.chosen;
    const top = judged('balanced').ranked[0];
    expect(top?.candidate.artifact).toBe(chosen?.candidate.artifact);
    expect(top?.speed).toEqual(chosen?.speed);
    expect(top?.memory).toEqual(chosen?.memory);
  });

  it('draws a candidate that was kept out with its reasons first', () => {
    const one = judged('balanced').filtered[0];
    if (one === undefined) throw new Error('the recorded ranking kept nothing out');
    const root = draw(() => <ul><CandidateShown one={filteredCandidate(one)} open /></ul>);
    expect(read(root.querySelector('summary'))).toContain(one.reasons.map((reason) => reason.code).join(', '));
    expect(read(root.querySelector('.notice'))).toContain(words.candidate.keptOut);
    expect(read(root.querySelector('.notice'))).toContain(one.reasons[0]?.detail.replaceAll('`', '') ?? 'never');
  });
});

describe('a model nobody here has run', () => {
  // A build of the knowledge base's candidates as a review carries it (spec F12, D-F12-144), of a
  // class that asks an acceptance. Every sentence of its licence is the document's: the page's
  // own words are only its labels and the step's name (D-F13-99, A-F13-38).
  const untested: Untested = {
    repo: 'example-owner/example-model-GGUF',
    revision: '0123456789abcdef0123456789abcdef01234567',
    file: 'example-model-Q4_K_M.gguf',
    bytes: 4_683_074_048,
    sha256: 'ab'.repeat(32),
    base: 'example-owner/example-model',
    popularity: 7,
    gated: false,
    read: '2026-11-19',
    licence: {
      claim: 'Each licence here is the one its uploader tagged; nobody has read it for you.',
      tag: 'other',
      name: 'example-licence',
      spdx: 'LicenseRef-example',
      commercial: 'limited',
      class: 'use-policy',
      restricted: 'use-policy',
      says: 'The licence forbids some uses, which its policy lists.',
      step: 'accept',
      describe: 'A licence with a policy that limits its use.',
      consent: ['licence'],
      page: 'https://huggingface.co/example-owner/example-model-GGUF'
    }
  };
  /** The recorded review of run 3, with its first other candidate a build of the tier. */
  function holdingOne(): Review {
    const one = structuredClone(review(3));
    const other = one.slots[0]?.others[0];
    if (other === undefined) throw new Error('the recorded review ranks no other candidate');
    other.untested = untested;
    return one;
  }

  it('begins its line with "Not yet tested", in the weight of the model\'s name and not as a badge', () => {
    const root = draw(() => <ReviewShown review={holdingOne()} />);
    const lines = all(root, '.slot > details .candidate summary');
    expect(read(lines[0])).toMatch(/^Not yet tested · /);
    expect(read(lines[0]?.querySelector('.title'))).toBe(words.candidate.untested.notYetTested);
    // The others are curated, and say nothing of the kind.
    for (const line of lines.slice(1)) expect(read(line)).not.toContain(words.candidate.untested.notYetTested);
  });

  it('says what is known and what is not, then the licence as the document states it, in that order, as text', () => {
    const other = holdingOne().slots[0]?.others[0];
    if (other === undefined) throw new Error('the review lost its candidate');
    const root = draw(() => <ul><CandidateShown one={rankedCandidate(other)} open /></ul>);
    const block = root.querySelector('.notice[data-kind="untested"]');
    const text = read(block);
    const said = [
      words.candidate.untested.notYetTested,
      words.candidate.untested.nobodyRan,
      untested.repo,
      untested.revision,
      untested.file,
      size(untested.bytes),
      untested.sha256,
      `${words.candidate.untested.madeFrom} ${untested.base ?? ''}`,
      words.candidate.untested.notKnownList,
      untested.licence.claim ?? 'never',
      `${words.candidate.untested.tagged} other (example-licence)`,
      untested.licence.spdx,
      untested.licence.says ?? 'never',
      `${words.candidate.untested.step} ${words.candidate.untested.steps.accept ?? 'never'} ${untested.licence.describe ?? ''}`
    ];
    let from = 0;
    for (const part of said) {
      const at = text.indexOf(part, from);
      expect(at, part).toBeGreaterThanOrEqual(from);
      from = at + part.length;
    }
    const link = block?.querySelector('a');
    expect(link?.getAttribute('href')).toBe(untested.licence.page);
    expect(read(link)).toBe(words.candidate.untested.repositoryPage);
  });

  it('shows a class and a step it has no word for by their words, and a class with no step as not offered', () => {
    const strange = structuredClone(untested);
    strange.licence.class = 'a-class-from-later' as Untested['licence']['class'];
    strange.licence.step = 'ask-twice' as NonNullable<Untested['licence']['step']>;
    const text = read(draw(() => <UntestedLine untested={strange} />));
    expect(text).toContain('a-class-from-later');
    expect(text).toContain(`${words.candidate.untested.step} ask-twice`);
    const none = structuredClone(untested);
    delete none.licence.step;
    expect(read(draw(() => <UntestedLine untested={none} />))).toContain(words.candidate.untested.noStep);
  });

  it('is on no curated candidate', () => {
    const root = draw(() => <ReviewShown review={review(3)} />);
    expect(root.querySelector('[data-kind="untested"]')).toBeNull();
    expect(read(root)).not.toContain(words.candidate.untested.notYetTested);
  });
});

/** A candidate of the recorded ranking, drawn open, as the tier build it is told it is. */
function UntestedLine(props: { untested: Untested }) {
  const one = judged('balanced').ranked[0];
  if (one === undefined) throw new Error('the recorded ranking ranks nothing');
  return (
    <ul>
      <CandidateShown one={{ ...rankedCandidate(one), untested: props.untested }} open />
    </ul>
  );
}

describe('the catalogue judged for this machine', () => {
  function section(ranking: Outcome<Ranking> | undefined, intent: string | undefined, on: Partial<Record<'intent' | 'model' | 'slot', string[]>> = {}) {
    return draw(() => (
      <JudgedSection
        served
        catalogue={doc(recorded('edge-planned', 'catalog'))}
        slot="text"
        intent={intent}
        model={undefined}
        onSlot={(value) => on.slot?.push(value)}
        onIntent={(value) => on.intent?.push(value)}
        onModel={(value) => on.model?.push(value ?? '')}
        ranking={ranking}
      />
    ));
  }

  it.each(['fastest', 'faster', 'balanced'] as const)('%s: shows the ranked candidates best first and those kept out', (intent) => {
    const ranking = judged(intent);
    const root = section(doc(ranking), intent);
    expect(ranking.ranked.length).toBeGreaterThan(0);
    expect(read(root)).toContain(words.judged.ranked({ n: String(ranking.ranked.length) }));
    expect(read(root)).toContain(words.judged.keptOut({ n: String(ranking.filtered.length) }));
    expect(all(root, 'ol.candidates > .candidate .title').map(read)).toEqual(ranking.ranked.map((one) => one.candidate.model));
    expect(all(root, 'ul.candidates > .candidate').length).toBe(ranking.filtered.length);
    expect(read(root)).not.toContain('Nothing in the catalogue meets');
    // The intent that was asked is the one marked, and the pickers can be used.
    expect((root.querySelector('input:checked') as HTMLInputElement).value).toBe(intent);
    expect(root.querySelector('fieldset')?.hasAttribute('disabled')).toBe(false);
  });

  it.each(['smarter'] as const)('%s: says that nothing ranks, as an answer, with every reason', (intent) => {
    const ranking = judged(intent);
    expect(ranking.ranked).toEqual([]);
    const root = section(doc(ranking), intent);
    expect(read(root)).toContain(`Nothing in the catalogue meets the intent ${intent} for the text slot on this machine.`);
    expect(read(root)).toContain('This is an answer, not a fault.');
    expect(all(root, 'ul.candidates > .candidate').length).toBe(ranking.filtered.length);
    expect(read(root)).toContain('BELOW_SPEED_FLOOR');
  });

  it('asks again when the intent, the model or the slot is changed, and says which machine is judged', () => {
    const on = { intent: [] as string[], model: [] as string[], slot: [] as string[] };
    const root = section(doc(judged('balanced')), 'balanced', on);
    (root.querySelector('input[value="faster"]') as HTMLInputElement).click();
    expect(on.intent).toEqual(['faster']);
    const model = root.querySelector('#pickers-model') as HTMLSelectElement;
    const catalogue = recorded<{ entries: { model: { id: string; title: string } }[] }>('edge-planned', 'catalog');
    expect([...model.options].map((option) => option.textContent)).toEqual([
      words.judged.modelEvery,
      ...catalogue.entries.map((entry) => entry.model.title)
    ]);
    model.value = catalogue.entries[1]?.model.id ?? '';
    model.dispatchEvent(new Event('change', { bubbles: true }));
    expect(on.model).toEqual([catalogue.entries[1]?.model.id]);
    expect(read(root.querySelector('#pickers-slot'))).toBe('text — Text generation.');
    expect(read(root)).toContain('Fire judges the machine profile saved in its state root');
    expect(read(root)).toContain('It never measures for this page.');
  });

  it('shows one model when one is asked for: its best file, and its files that were kept out', () => {
    const one = recorded<Ranking>('edge-planned', 'judged-one-model');
    const root = section(doc(one), 'fastest');
    const models = new Set([...one.ranked, ...one.filtered].map((each) => each.candidate.model));
    expect(models.size).toBe(1);
    expect(all(root, '.candidate').length).toBe(one.ranked.length + one.filtered.length);
  });

  it("shows the server's answer for a model the release does not hold, and for a question it does not take", async () => {
    const fetch: Fetch = () => Promise.resolve(response('edge-planned', 'judged-unknown-model'));
    const unknown = await get('/fire/v1/catalog/models', {}, { fetch, query: { slot: 'text', intent: 'fastest', model: 'kind.absent' } });
    const text = read(section(unknown, 'fastest'));
    expect(text).toContain('Fire says: the release in use holds no model with the id the query names');
    expect(text).toContain('Code not_found, reason MODEL_NOT_IN_CATALOG, HTTP status 404');
    const refused = recorded<{ error: { reason: string } }>('edge-planned', 'judged-unknown-intent');
    expect(refused.error.reason).toBe('QUERY_INVALID');
  });

  it('never sends a word the contract does not have: the question is not asked at all', async () => {
    const seen: string[] = [];
    const outcome = await get('/fire/v1/catalog/models', {}, { fetch: replay('edge-planned', seen), query: { slot: 'text', intent: 'cleverest' } });
    expect(outcome).toEqual({ kind: 'unexpected', status: 0 });
    expect(seen).toEqual([]);
  });

  it('says that nothing ranks without a saved profile, with the reason the estimator gives', () => {
    const ranking = recorded<Ranking>('edge-synced', 'judged-balanced');
    expect(ranking.ranked).toEqual([]);
    const text = read(section(doc(ranking), 'balanced'));
    expect(text).toContain('Nothing in the catalogue meets the intent balanced');
    expect(text).toContain('BANDWIDTH_UNKNOWN');
  });

  it('is empty, in the words of the server, when no knowledge base is in use', async () => {
    const outcome = await get('/fire/v1/catalog/models', {}, { fetch: replay('edge-empty'), query: { slot: 'text', intent: 'balanced' } });
    const text = read(section(outcome, 'balanced'));
    expect(text).toContain(words.judged.empty);
    expect(text).toContain('Code kb_not_synced');
  });

  it('asks nothing until something is chosen', () => {
    expect(read(section(undefined, undefined))).toContain(words.judged.pick);
  });
});

describe('the hardware class', () => {
  const machine = doc(recorded<MachineProfile>('edge-planned', 'machine'));

  it('is drawn from its own resource, with the release, the rules and the profile it was worked out for', () => {
    const one = recorded<HardwareClass>('edge-planned', 'machine-class');
    expect('file' in one.profile).toBe(true);
    const root = draw(() => <MachineSection machine={machine} hardwareClass={doc(one)} classServed />);
    const text = read(root);
    expect(text).toContain(`Class ${one.hardware_class ?? ''}`);
    expect(text).toContain(`Tier ${one.tier ?? ''} —`);
    expect(text).toContain(`Tags ${one.tags.join(', ')}`);
    expect(text).toContain(`Memory a model may use ${size(one.usable_model_memory_bytes ?? 0)} by the rule ${one.usable_model_memory_rule ?? ''}`);
    expect(text).toContain(`Worked out with knowledge-base release ${String(one.release)}, version of the rules ${String(one.rules_version)}`);
    expect(text).toContain('Worked out for the profile saved in the state root, read at');
    expect(text).toContain(`${words.machine.classWarnings} ${words.machine.noClassWarnings}`);
    // Where the profile is kept is the machine's business, not the page's: the path is not drawn.
    expect(text).not.toContain('profile.json');
    expect(text).not.toContain('This server does not say which hardware class');
  });

  it('says a quick look was judged when no profile is saved', () => {
    const one = recorded<HardwareClass>('edge-synced', 'machine-class');
    expect('probed' in one.profile).toBe(true);
    const text = read(draw(() => <MachineSection machine={machine} hardwareClass={doc(one)} classServed />));
    expect(text).toContain('Worked out for a look at the machine made on the spot: fast — Facts only, no measurement.');
  });

  it('is empty, in the words of the server, when no knowledge base is in use', async () => {
    const outcome = await get('/fire/v1/machine/class', {}, { fetch: replay('edge-empty') });
    const text = read(draw(() => <MachineSection machine={machine} hardwareClass={outcome} classServed />));
    expect(text).toContain(words.machine.classNeedsKnowledge);
    expect(text).toContain('Code kb_not_synced');
  });
});

describe("a brain's minimum", () => {
  it('is said with the names the contract gives the facts, and a unit only where the path states one', () => {
    const list = recorded<BrainList>('edge-planned', 'brain');
    const terms = list.brains.flatMap((brain) => brain.minimum_terms ?? []);
    expect(terms.length).toBeGreaterThan(4);
    const text = read(draw(() => <BrainsSection brains={doc(list)} />));
    for (const term of terms) {
      if (term.fact === 'memory.total_bytes') expect(text).toContain(`Installed memory, as the system reports it: at least ${size(term.value as number)} memory.total_bytes`);
      if (term.fact === 'cpu.cores.logical') {
        expect(text).toContain(`Logical processors, which is what a thread count is set from: at least ${String(term.value)} cpu.cores.logical`);
      }
      if (term.fact === 'storage[state_root].free_bytes') {
        expect(text).toContain(`Free space right now (Fire's state root is on it.): at least ${size(term.value as number)}`);
      }
      if (term.fact === 'network.online') expect(text).toContain('Whether there is a route out: must be yes network.online');
    }
    expect(new Set(terms.map((term) => term.fact))).toEqual(
      new Set(['memory.total_bytes', 'cpu.cores.logical', 'storage[state_root].free_bytes', 'network.online'])
    );
    // The sentence of fact paths and byte counts is not what a person reads.
    expect(text).not.toContain('memory.total_bytes at least 4294967296');
  });

  it('shows a fact the contract does not describe by its path, and a number without a unit as the number it is', () => {
    const list: BrainList = {
      source: 'a test',
      brains: [
        {
          id: 'kind.one',
          title: 'One',
          kind: 'local',
          licence: 'none',
          commercial: true,
          evaluated: false,
          minimum: 'the sentence',
          minimum_terms: [
            { fact: 'not.a.known_fact', comparison: 'at_most', value: 3 },
            { fact: 'os.family', comparison: 'equals', value: 'linux' }
          ]
        },
        { id: 'kind.two', title: 'Two', kind: 'cloud', licence: 'none', commercial: true, evaluated: false, minimum: 'only a sentence' }
      ]
    };
    const text = read(draw(() => <BrainsSection brains={doc(list)} />));
    expect(text).toContain('not.a.known_fact: at most 3');
    expect(text).toContain('must be linux os.family');
    expect(text).toContain('only a sentence');
  });
});

/** The events of a recorded stream, as the reader hands them on. */
function recordedEvents(set: string): StreamEvent[] {
  return new FrameDecoder()
    .feed(bytes(set, 'events'))
    .flatMap((frame) => (frame.kind === 'event' && frame.event !== 'hello' ? [{ event: frame.event, id: frame.id, data: frame.data }] : []));
}

describe("a run's events", () => {
  const events = recordedEvents('edge-live');

  it('were recorded from a plan made in another process: its states, its choice and its review', () => {
    const kinds = events.map((event) => event.event);
    expect(kinds[0]).toBe('state_entered');
    expect(kinds).toContain('candidate_chosen');
    expect(kinds.at(-1)).toBe('review_ready');
    expect(new Set(events.map((event) => (JSON.parse(event.data) as { run_id: string }).run_id)).size).toBe(1);
  });

  it('are drawn one sentence each, from their types, in the order they arrived', () => {
    const root = draw(() => <StreamSection state={{ kind: 'connecting' }} events={events} />);
    const lines = all(root, '.events > li').map(read);
    expect(lines.length).toBe(events.length);
    expect(lines[0]).toContain('The run entered KB_SYNC — Fetch and verify the knowledge base.');
    const chosen = lines.find((line) => line.includes('A candidate was chosen for the text slot:'));
    expect(chosen).toContain("Chosen by default — The knowledge base's deterministic default.");
    expect(lines.at(-1)).toContain('The review of plan 1 is ready. Every slot has a choice: yes');
    expect(read(root)).not.toContain(words.stream.unknownEvent);
    expect(read(root)).toContain(words.stream.noReplay);
  });

  it('of a plan being carried out are drawn too: an action started and ended, a service, an undo', () => {
    // Made here, not recorded: the ids are made up, and each event is one a setup writes.
    const head = { run_id: 'run_01M7DHSF5MAW2ZAS6BR8XFM8W5', at: '2026-11-14T17:28:17.304Z' };
    const carried: StreamEvent[] = [
      { type: 'step_started', seq: 23, n: 1, recipe: 'engine.a/install', step: 'get', kind: 'fetch' },
      { type: 'step_finished', seq: 24, n: 1, result: 'ok' },
      { type: 'step_started', seq: 31, n: 5, recipe: 'store/model', kind: 'fetch' },
      { type: 'step_finished', seq: 32, n: 5, result: 'failed', code: 'DIGEST_MISMATCH' },
      { type: 'service_state', seq: 36, n: 7, service: 'svc_01M7DHT1FBEBN1NRNMTASVP54F', state: 'ready' },
      { type: 'undo_applied', seq: 40, undo_ref: 3, kept: false },
      { type: 'undo_applied', seq: 41, undo_ref: 2, kept: true }
    ].map((event) => ({ event: event.type, id: String(event.seq), data: JSON.stringify({ ...head, ...event }) }));
    const root = draw(() => <StreamSection state={{ kind: 'connecting' }} events={carried} />);
    const lines = all(root, '.events > li').map(read);
    expect(lines.length).toBe(carried.length);
    expect(lines[0]).toContain('Action 1 of the plan was started: fetch');
    expect(lines[0]).toContain('engine.a/install get');
    expect(lines[1]).toContain('Action 1 of the plan ended: ok');
    expect(lines[2]).toContain('store/model');
    expect(lines[3]).toContain('Action 5 of the plan ended: failed');
    expect(lines[3]).toContain('Its code: DIGEST_MISMATCH');
    expect(lines[4]).toContain('svc_01M7DHT1FBEBN1NRNMTASVP54F is now ready');
    expect(lines[5]).toContain('Undo record 3 was applied:');
    expect(lines[6]).toContain('Undo record 2 was kept on purpose');
    expect(read(root)).not.toContain(words.stream.unknownEvent);
  });
});

// The page reading again on a run's events, and the judged catalogue asked for the intent a person
// picks, are tested over the whole page in src/setup/view.test.tsx; the way out of an undecided
// slot is tested on the review above.

describe('a way back and an alternate (spec F13, D-F13-29)', () => {
  it('draws a rollback action apart and an alternate under its own heading; a review without them draws neither', () => {
    // A review written by `fire plan`, byte for byte: see apps/web/testdata/README.md.
    const plain = JSON.parse(
      readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/first-path.review.json'), 'utf8')
    ) as Review;
    const plainText = read(draw(() => <ReviewShown review={plain} />));
    expect(plainText).not.toContain(words.review.undoing);
    expect(plainText).not.toContain(words.review.alternates);

    const first = plain.actions?.[0];
    if (first === undefined) throw new Error('the recorded review lists no action');
    const wayBack: ActionPreview = { ...first, n: 99, step: { ...first.step, id: 'power-back', phase: 'rollback' } };
    const alternate: Alternate = {
      recipe: first.step.recipe,
      step: 'check',
      alt: 'fall-back',
      variant: 'other-variant',
      actions: [{ ...first, n: 1 }],
      actions_sha256: 'a'.repeat(64)
    };
    const given: Review = {
      ...plain,
      actions: [...(plain.actions ?? []), wayBack],
      plan: { ...plain.plan, alternates: [alternate], alternates_sha256: 'b'.repeat(64) }
    };
    const text = read(draw(() => <ReviewShown review={given} />));
    // The way back is drawn under its own heading, after what a setup would carry out.
    const under = text.indexOf(words.review.undoing);
    expect(under).toBeGreaterThan(text.indexOf(words.review.actions));
    expect(text.indexOf(`${words.review.action} 99`)).toBeGreaterThan(under);
    expect(text).toContain('#power-back');
    // The alternate: the step, the variant, its action and the two digests.
    expect(text).toContain(words.review.alternates);
    expect(text).toContain(`${first.step.recipe}#check`);
    expect(text).toContain('other-variant');
    expect(text).toContain('a'.repeat(64));
    expect(text).toContain('b'.repeat(64));
  });
});
