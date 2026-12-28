// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// A person's choice of a model on the review (spec F13, D-F13-101, D-F13-102; A-F13-37), over what
// a real `fire serve` sent in `setup-elevated`: a plan made again with a wider permission names
// the model the person chose, and names none where the choice was the knowledge base's; and each
// candidate's button is named in one sentence, with its model. The browser suite found both
// (spec F20, §9.11): the first by a setup that failed to download a model nobody had chosen, the
// second in the name a screen reader is given.

import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { Plan, Review, RunRecord } from '../shared/api/fire-v1.gen';
import { all, draw, read } from '../test/dom';
import { document as recorded } from '../test/recordings';
import { settled } from '../test/wait';
import { ReviewCard } from './cards/Review';
import { FireProvider, type Fire } from './fire';

const SET = 'setup-elevated';
const w = words.reviewCard;

/** The first plan's review: made for changes up to S2, with a step that a wider permission would change. */
const first = (): Review => recorded<Review>(SET, 'run-1.review');

/** The review as it reads once the person has chosen the first of the other candidates. */
function chosenByThePerson(): { review: Review; model: string } {
  const review = first();
  const slot = review.slots[0];
  const other = slot?.others[0];
  if (slot === undefined || other === undefined) throw new Error('the recorded review holds no other candidate');
  return {
    review: { ...review, slots: [{ ...slot, chosen: other, chosen_by: 'user', others: slot.others.slice(1) }, ...review.slots.slice(1)] },
    model: other.candidate.model
  };
}

/** The review's card, and every command it sent. */
function card(review: Review): { root: HTMLElement; sent: { route: string; body: unknown }[] } {
  const run = recorded<RunRecord>(SET, 'run-1');
  const sent: { route: string; body: unknown }[] = [];
  const fire: Fire = {
    read: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
    send: (route, _parameters, body) => {
      sent.push({ route, body });
      return Promise.resolve({ kind: 'document', document: run as never });
    },
    serves: () => true,
    reading: () => 1
  };
  const root = draw(() => (
    <FireProvider value={fire}>
      <ReviewCard
        review={{ kind: 'document', document: review }}
        plan={{ kind: 'document', document: recorded<Plan>(SET, 'run-1.plan') }}
        run={run}
        journal={{ kind: 'document', document: { total: 0, records: [] } }}
        setup={{ run_id: run.run_id, waiting: 'approval', offers: ['plan', 'pick', 'approve'] }}
        intent={undefined}
        workload={undefined}
        model={undefined}
      />
    </FireProvider>
  ));
  return { root, sent };
}

const button = (root: HTMLElement, text: string): HTMLButtonElement => {
  const found = all(root, 'button').find((one) => read(one) === text);
  if (found === undefined) throw new Error(`the card has no button "${text}"`);
  return found as HTMLButtonElement;
};

describe('a plan made again with a wider permission (D-F13-101)', () => {
  it('names the model the person chose on the plan before', async () => {
    const { review, model } = chosenByThePerson();
    const { root, sent } = card(review);
    button(root, w.planWithGrant).click();
    await settled(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ route: '/fire/v1/runs', body: { kind: 'setup', intent: 'balanced', model, max_class: 'S4' } });
  });

  it('names no model where the choice was the knowledge base’s', async () => {
    const { root, sent } = card(first());
    button(root, w.planWithGrant).click();
    await settled(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({ route: '/fire/v1/runs', body: { kind: 'setup', intent: 'balanced', max_class: 'S4' } });
  });
});

describe('the button that chooses another candidate (D-F13-102)', () => {
  it('is named in one sentence with its model, and shows the sentence without it', () => {
    const review = first();
    const others = review.slots[0]?.others ?? [];
    expect(others.length).toBeGreaterThan(0);
    const { root } = card(review);
    const buttons = all(root, 'button').filter((one) => read(one) === w.pick);
    expect(buttons.map((one) => one.getAttribute('aria-label'))).toEqual(others.map((other) => w.pickNamed({ model: other.candidate.model })));
    // The name begins with what is shown, so that someone who speaks the button's text names it.
    for (const one of buttons) expect(one.getAttribute('aria-label')?.startsWith(read(one))).toBe(true);
  });
});
