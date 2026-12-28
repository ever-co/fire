// SPDX-License-Identifier: Apache-2.0
// A run's events, as the stream carries them (spec F13, D-F13-25).
//
// The stream's reader hands on every event as the text the server sent. This is where the
// kinds of event a run publishes are told from anything else, by the type the contract gives
// them. An event this page does not know stays text and is shown as it was sent.

import type { RunEvent } from './fire-v1.gen';
import type { StreamEvent } from './stream';

/** The kinds of event a run publishes. The check below fails to compile when the contract gains one. */
export const KINDS = [
  'state_entered',
  'question_asked',
  'candidate_chosen',
  'choice_refused',
  'slot_undecided',
  'review_ready',
  'step_started',
  'step_finished',
  'service_state',
  'undo_applied',
  'elevation_requested',
  'progress',
  'waiting_reboot',
  'approved'
] as const satisfies readonly RunEvent['type'][];

/**
 * The events Fire sends on the same stream that are not something a setup did (spec F13, D-F13-103): a whole document
 * as it stood when something changed (`status`, `services`; F12's `status_events`) and the machine's readings, sent
 * by the clock (`sample`; F18). The dashboard reads them. The setup view's list of what arrived leaves them out.
 */
export const NOT_OF_A_SETUP: readonly string[] = ['status', 'services', 'sample'];

type Unlisted = Exclude<RunEvent['type'], (typeof KINDS)[number]>;
/** `true` only while every kind of the contract is listed above. */
export const EVERY_KIND_IS_LISTED: [Unlisted] extends [never] ? true : never = true;

/** The event as a run's event, or `undefined` when it is not one this page knows. */
export function asRunEvent(event: StreamEvent): RunEvent | undefined {
  if (!(KINDS as readonly string[]).includes(event.event)) return undefined;
  let data: unknown;
  try {
    data = JSON.parse(event.data);
  } catch {
    return undefined;
  }
  if (typeof data !== 'object' || data === null) return undefined;
  const { type, run_id, seq, at } = data as Record<string, unknown>;
  if (type !== event.event || typeof run_id !== 'string' || typeof seq !== 'number' || typeof at !== 'string') return undefined;
  return data as RunEvent;
}
