// SPDX-License-Identifier: Apache-2.0
// The page's own sentences, for finding its controls by the names a person reads (spec F20,
// D-F20-47).
//
// The suite takes them from the page's catalogue and types none of them: a sentence that changes
// changes here with it, and what the suite holds the page to is what its controls do, not how
// they are worded — the wording has its own tests beside the page.

import { enGB } from '../../web/src/i18n/en-GB.ts';

/** The setup view's sentences. */
export const setup = enGB.setup;
/** The dashboard's sentences. */
export const board = enGB.dashboard;
/** The frame's: the two areas. */
export const frame = enGB.frame;
/** What every part says the same way. */
export const common = enGB.common;

/** "Step n: name", as the timeline and the step's heading say it. */
export function step(name: keyof typeof enGB.setup.steps.names): string {
  const order = ['welcome', 'knowledge', 'brain', 'machine', 'what-for', 'review', 'setting-up', 'measured', 'ready', 'plan-again'] as const;
  return setup.steps.numbered({ n: String(order.indexOf(name) + 1), name: setup.steps.names[name] });
}
