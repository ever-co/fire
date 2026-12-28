// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// Which area opens (spec F14, D-F14-1, A-F14-2): the rule over every recorded status, and a
// person's own choice holding until they make another.

import { readdirSync, readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { App } from '../App';
import { board, frame, words } from '../i18n/locale';
import type { Status } from '../shared/api/fire-v1.gen';
import { all, draw } from '../test/dom';
import { folder, replay, sets } from '../test/recordings';
import { settled } from '../test/wait';
import { areaFor } from './area';

/** Every status a real `fire serve` sent, by the set and file it is kept in. */
function recordedStatuses(): { at: string; status: Status }[] {
  return sets().flatMap((set) =>
    readdirSync(folder(set))
      .filter((file) => /^status.*\.json$/.test(file))
      .map((file) => ({ at: `${set}/${file}`, document: JSON.parse(readFileSync(`${folder(set)}${file}`, 'utf8')) as unknown }))
      .filter((one): one is { at: string; document: Status } => typeof (one.document as { state?: unknown }).state === 'string')
      .map((one) => ({ at: one.at, status: one.document }))
  );
}

/** The area each recording opens, as the rule's table says it: the cases of D-F14-1 one by one. */
const EXPECTED: Readonly<Record<string, 'setup' | 'dashboard'>> = {
  'beta-empty/status.json': 'setup',
  'dash-refusals/status-end.json': 'dashboard',
  'dash-refusals/status.json': 'dashboard',
  'dash-served/status-end.json': 'dashboard',
  'dash-served/status-new.json': 'setup',
  'dash-served/status-stopped.json': 'dashboard',
  'dash-served/status.json': 'dashboard',
  'dash-settings/status-checked.json': 'dashboard',
  'dash-settings/status-sent.json': 'dashboard',
  'dash-settings/status.json': 'dashboard',
  'dash-stream/status.json': 'dashboard',
  'dash-usage/status.json': 'dashboard',
  'edge-empty/status.json': 'setup',
  'edge-live/status.json': 'setup',
  'edge-planned/status.json': 'setup',
  'edge-synced/status.json': 'setup',
  // What an older Fire answered (`fixtures/m5-rerun/NOTE.md`): the same rule.
  'm5-rerun/status-done.json': 'dashboard',
  'm5-rerun/status-rerun.json': 'setup',
  'setup-elevated/status-done.json': 'dashboard',
  'setup-elevated/status-restarted.json': 'setup',
  'setup-elevated/status-review.json': 'setup',
  'setup-elevated/status-waiting-reboot.json': 'setup',
  'setup-elevated/status.json': 'setup',
  'setup-first-run/status-measured.json': 'setup',
  'setup-first-run/status-new.json': 'setup',
  'setup-first-run/status-synced.json': 'setup',
  'setup-refusals/status-cancelled.json': 'setup',
  'setup-refusals/status-carrying.json': 'setup',
  'setup-refusals/status-declined.json': 'setup',
  'setup-refusals/status-locked.json': 'setup',
  'setup-refusals/status.json': 'setup',
  'setup-rerun/status-done.json': 'dashboard',
  // Ready, and the hardware changed since the configuration was planned: Setup, to plan again.
  'setup-rerun/status-rerun.json': 'setup',
  'setup-undo/status-undone-models.json': 'setup',
  'setup-undo/status-undone.json': 'setup',
  'setup-undo/status.json': 'dashboard'
};

describe('the area that opens', () => {
  it('the_area_opened_is_the_rule_over_every_recorded_status', () => {
    const recorded = recordedStatuses();
    expect(recorded.map((one) => one.at).sort()).toEqual(Object.keys(EXPECTED).sort());
    for (const one of recorded) expect(areaFor(one.status), one.at).toBe(EXPECTED[one.at]);
  });

  it('opens Setup for each word of the rule, and the dashboard otherwise', () => {
    for (const state of ['new', 'setting_up', 'tuning', 'error']) expect(areaFor({ state }), state).toBe('setup');
    for (const state of ['ready', 'degraded', 'updating']) expect(areaFor({ state }), state).toBe('dashboard');
    expect(areaFor({ state: 'ready', setup: { waiting: 'approval' } })).toBe('setup');
    expect(areaFor({ state: 'ready', setup: { rerun: { reason: 'GPU_CHANGED' } } })).toBe('setup');
    expect(areaFor({ state: 'ready', setup: { waiting: null, rerun: null } })).toBe('dashboard');
    // A state word this build does not know opens the dashboard, which draws the word as it is.
    expect(areaFor({ state: 'paused' })).toBe('dashboard');
  });

  it('a_person_s_choice_of_area_holds_until_another', async () => {
    const root = draw(() => <App fetch={replay('setup-rerun')} />);
    await settled(() => expect(root.querySelector('h1')?.textContent).toBe(board.title));
    const area = (name: string): HTMLButtonElement => all(root, 'nav.areas button').find((button) => button.textContent === name) as HTMLButtonElement;
    expect(area(frame.dashboard).getAttribute('aria-current')).toBe('true');
    expect(area(frame.setup).getAttribute('aria-current')).toBeNull();

    area(frame.setup).click();
    await settled(() => expect(root.querySelector('h1')?.textContent).toBe(words.page.title));
    expect(area(frame.setup).getAttribute('aria-current')).toBe('true');

    area(frame.dashboard).click();
    await settled(() => expect(root.querySelector('h1')?.textContent).toBe(board.title));
    // The dashboard's own way to Setup is the same choice.
    const planAgain = all(root, 'button').find((button) => button.textContent === board.overview.planAgain) as HTMLButtonElement;
    planAgain.click();
    await settled(() => expect(root.querySelector('h1')?.textContent).toBe(words.page.title));
  });
});
