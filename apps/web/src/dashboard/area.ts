// SPDX-License-Identifier: Apache-2.0
// Which area of the application opens for which of the server's words (spec F14, D-F14-1).
//
// The rule is presentation, like the setup view's step table (F13 D-F13-34): it decides which
// panel a person sees first, never what Fire does. Setup opens while a setup is under way, waits
// for the person, failed with nothing served, or the hardware changed since the configuration was
// planned; the dashboard otherwise.

/** The two areas of the application. */
export const AREAS = ['setup', 'dashboard'] as const;
export type Area = (typeof AREAS)[number];

/** What the rule reads of `Status`: each value as the server states it. */
export interface AreaWords {
  state: string;
  setup?: { waiting?: string | null; rerun?: unknown } | null;
}

/** The states in which Setup opens: new, a setup under way or tuning, and a setup that failed with nothing served. */
const SETUP_STATES: readonly string[] = ['new', 'setting_up', 'tuning', 'error'];

/** The area the rule opens for a status. */
export function areaFor(status: AreaWords): Area {
  if (SETUP_STATES.includes(status.state)) return 'setup';
  if (status.setup?.waiting !== null && status.setup?.waiting !== undefined) return 'setup';
  if (status.setup?.rerun !== null && status.setup?.rerun !== undefined) return 'setup';
  return 'dashboard';
}
