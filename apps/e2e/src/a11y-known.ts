// SPDX-License-Identifier: Apache-2.0
// What the accessibility scan found in the pages as they are, and has not been mended yet
// (spec F20, D-F20-48).
//
// The scan runs every rule at every step and allows no violation. A rule is never turned off. An
// element is left out of one rule's result only by an entry here, which names the rule, the
// element, why it is not mended in the pull request that found it, and the task that mends it and
// removes the entry. The list is meant to end empty; an entry that no longer matches anything fails
// the journey, so the list cannot outlive what it excuses.

export interface Known {
  /** The rule's id, as axe names it. */
  rule: string;
  /** A CSS selector: a violation's node is left out when it matches this, or is inside one that does. */
  within: string;
  /** The one width of the window it is found at, where it is found at one only. */
  width?: number;
  /** Why it is here and not mended. */
  why: string;
  /** The task that mends it. */
  task: string;
}

export const KNOWN: readonly Known[] = [];
