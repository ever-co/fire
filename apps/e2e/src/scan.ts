// SPDX-License-Identifier: Apache-2.0
// What every step and page of a journey is held to, at the width it runs at (spec F20, D-F20-47,
// D-F20-48): no sideways scroll, and no violation of the accessibility rules.
//
// Both are soft: the journey goes on, so that one run lists every place that fails, and the test
// fails at its end.

import { AxeBuilder } from '@axe-core/playwright';
import { expect, type Page } from '@playwright/test';

import { KNOWN, type Known } from './a11y-known.ts';

/** WCAG 2.0, 2.1 and 2.2 at levels A and AA, as axe tags its rules. */
const RULES = ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'];

/** The entries of the list that left something out in this worker's journey. */
const used = new Set<Known>();

export interface Finding {
  rule: string;
  impact: string | null;
  help: string;
  /** The elements, each as the selector axe gives and the markup it saw. */
  nodes: { target: string; html: string }[];
}

/** Whether an entry of the list is about this width. */
const applies = (known: Known, width: number | undefined): boolean => known.width === undefined || known.width === width;

/** The page as it stands now, named `where` in what a failure says. */
export async function held(page: Page, where: string): Promise<void> {
  const width = await page.evaluate(() => ({
    document: document.documentElement.scrollWidth,
    window: document.documentElement.clientWidth
  }));
  expect.soft(width.document, `${where}: the page is wider than the window, so it scrolls sideways`).toBeLessThanOrEqual(width.window);

  const result = await new AxeBuilder({ page }).withTags(RULES).analyze();
  // A scan that judged nothing would find nothing: it has to have held the page to some rule.
  expect.soft(result.passes.length, `${where}: the accessibility scan ran no rule on this page`).toBeGreaterThan(0);
  const findings: Finding[] = [];
  for (const violation of result.violations) {
    const nodes: Finding['nodes'] = [];
    for (const node of violation.nodes) {
      const target = node.target.map(String).join(' ');
      const known = await excused(page, violation.id, target);
      if (known === undefined) nodes.push({ target, html: node.html });
      else used.add(known);
    }
    if (nodes.length > 0) findings.push({ rule: violation.id, impact: violation.impact ?? null, help: violation.help, nodes });
  }
  expect.soft(findings, `${where}: the accessibility scan (each rule, then each element)`).toEqual([]);
}

/** The entry of the list that leaves this element out of this rule's result, if there is one. */
async function excused(page: Page, rule: string, target: string): Promise<Known | undefined> {
  const width = page.viewportSize()?.width;
  for (const known of KNOWN) {
    if (known.rule !== rule || !applies(known, width)) continue;
    const inside = await page
      .locator(target)
      .first()
      .evaluate((element, within) => element.closest(within) !== null, known.within)
      .catch(() => false);
    if (inside) return known;
  }
  return undefined;
}

/** The entries of the list about this width that excused nothing in this worker's journey. */
export function stale(width: number | undefined): Known[] {
  return KNOWN.filter((known) => applies(known, width) && !used.has(known));
}
