// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// A plan a policy left to a person (spec F13, D-F13-104, A-F13-39), drawn from the review that
// `fire serve` wrote for F19's A-F19-48: `testdata/policy-refusal.review.json`. That Rust test
// (`fire-cli` `tests/path.rs`) holds what this test reads of the file, the refusal and each step's
// number, recipe, variant and class, to what the host writes, so what is drawn here is the server's
// document and not one typed for the page.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import type { PolicyRefusal, Review } from '../shared/api/fire-v1.gen';
import { vocabulary } from '../shared/api/vocabulary.gen';
import { count } from '../shared/format';
import { draw, read } from '../test/dom';
import { ReviewShown } from './sections/Review';
import { words } from '../i18n/locale';

/** The review as the host wrote it, read again for each test. */
function written(): Review {
  return JSON.parse(
    readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/policy-refusal.review.json'), 'utf8')
  ) as Review;
}

function refusalOf(review: Review): PolicyRefusal {
  const refusal = review.policy_refusal;
  if (refusal === undefined || refusal === null) throw new Error('the review holds no refusal');
  return refusal;
}

/** The card of step `n`: the item of the review's list whose heading is that step's. */
function stepCard(root: HTMLElement, n: number): HTMLElement {
  const heading = `${words.plan.step} ${count(n)}`;
  const card = [...root.querySelectorAll<HTMLElement>('li')].find((item) => read(item.querySelector('h1, h2, h3, h4, h5, h6')) === heading);
  if (card === undefined) throw new Error(`no card for step ${n}`);
  return card;
}

/** A sentence of the server's as the page reads it out: its marks drawn, not shown, and its lines run on. */
function asRead(sentence: string): string {
  return sentence.replace(/`/g, '').replace(/\s+/g, ' ').trim();
}

describe('a plan a policy left to a person', () => {
  it('is the review the host wrote: a refusal naming a step of class S3 or S4 whose variant is derived', () => {
    const review = written();
    const refusal = refusalOf(review);
    expect(refusal.code).toBe('CONSENT_MISSING');
    const left = refusal.unverified ?? [];
    expect(left.length).toBeGreaterThan(0);
    for (const one of left) {
      const step = review.steps.find((each) => each.n === one.n);
      expect(step?.recipe).toBe(one.recipe);
      expect(step?.variant).toBe(one.variant);
      expect(['S3', 'S4']).toContain(step?.safety);
      expect(one.provenance).toBe('derived');
    }
  });

  it('says on each step it left that nobody has verified its variant, with the variant, the recipe and the provenance', () => {
    const review = written();
    const left = refusalOf(review).unverified ?? [];
    const root = draw(() => <ReviewShown review={review} writes />);
    const derived = vocabulary.ProvenanceStatus.find((entry) => entry.word === 'derived');
    if (derived === undefined) throw new Error('the contract has no word `derived`');
    for (const one of left) {
      const card = stepCard(root, one.n);
      const notice = card.querySelector('[data-kind="unverified"]');
      expect(read(notice)).toBe(words.reviewCard.policyLeftStep({ variant: one.variant, recipe: one.recipe }).join(''));
      // The variant and the recipe are identifiers, not words of the page.
      const ids = [...(notice?.querySelectorAll('code.id') ?? [])].map((id) => id.textContent);
      expect(ids).toEqual([one.variant, one.recipe]);
      expect(read(card)).toContain(`${words.plan.provenance} derived — ${asRead(derived.means)}`);
    }
  });

  it('says it on no other step', () => {
    const review = written();
    const named = new Set((refusalOf(review).unverified ?? []).map((one) => one.n));
    const others = review.steps.filter((step) => !named.has(step.n));
    expect(others.length).toBeGreaterThan(0);
    const root = draw(() => <ReviewShown review={review} writes />);
    for (const step of others) {
      const card = stepCard(root, step.n);
      expect(card.querySelector('[data-kind="unverified"]')).toBeNull();
      expect(read(card)).not.toContain(words.plan.provenance);
    }
  });

  it('says beside the approval what the policy said, in its words, with its code', () => {
    const review = written();
    const refusal = refusalOf(review);
    const root = draw(() => <ReviewShown review={review} writes approval={words.plan.approveBelow} />);
    const notice = root.querySelector('[data-kind="policy-refused"]');
    expect(notice).not.toBeNull();
    const said = read(notice);
    expect(said).toBe(`${words.reviewCard.policyRefused} ${asRead(refusal.detail)} ${refusal.code}`);
    // The policy's sentence is the server's, marked as English, and is drawn under the approval.
    expect(notice?.querySelector('p[lang="en"]')).not.toBeNull();
    expect(read(root)).toContain(`${words.review.approval} ${words.plan.approveBelow} ${words.reviewCard.policyRefused}`);
  });

  it('draws none of it for a review without the refusal', () => {
    const review = written();
    delete review.policy_refusal;
    const root = draw(() => <ReviewShown review={review} writes />);
    expect(root.querySelector('[data-kind="unverified"]')).toBeNull();
    expect(root.querySelector('[data-kind="policy-refused"]')).toBeNull();
    const text = read(root);
    expect(text).not.toContain(words.reviewCard.policyRefused);
    expect(text).not.toContain(words.plan.provenance);
  });

  it('says so where the knowledge base states no provenance for the variant', () => {
    const review = written();
    const refusal = refusalOf(review);
    const [first] = refusal.unverified ?? [];
    if (first === undefined) throw new Error('the refusal names no step');
    review.policy_refusal = { ...refusal, unverified: [{ n: first.n, recipe: first.recipe, variant: first.variant }] };
    const root = draw(() => <ReviewShown review={review} writes />);
    expect(read(stepCard(root, first.n))).toContain(`${words.plan.provenance} ${words.plan.provenanceNotStated}`);
  });
});
