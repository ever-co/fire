// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The parts every page is made of (spec F14, D-F14-5, D-F14-8, D-F14-9; A-F14-5, A-F14-6 over
// hand-made `offers` lists — the recorded half comes with the recordings of D-F14-23).

import { createSignal, type JSX } from 'solid-js';
import { describe, expect, it, vi } from 'vitest';

import { board as words } from '../i18n/locale';
import type { Outcome } from '../shared/api/client';
import type { Fire } from '../setup/fire';
import { all, draw, read } from '../test/dom';
import { settled } from '../test/wait';
import { BoardProvider, type Board } from './board';
import { AlertShown, placeOf, type Place } from './parts/Alert';
import { Offers } from './parts/Offers';
import { Served } from './parts/Served';

/** A board whose server names the features given, or whose status is not known yet. */
function boardOf(served: readonly string[] | undefined, read: Fire['read'] = () => Promise.reject(new Error('nothing may be read'))): Board {
  const fire: Fire = {
    read,
    send: () => Promise.reject(new Error('nothing may be sent')),
    serves: (feature) => (served === undefined ? undefined : served.includes(feature)),
    reading: () => 1
  };
  return {
    fire,
    status: () => undefined,
    document: () => undefined,
    stream: () => ({ kind: 'connecting' }),
    on: () => undefined,
    openSetup: () => undefined,
    openPage: () => undefined
  };
}

const inBoard = (board: Board, view: () => JSX.Element): HTMLElement => draw(() => <BoardProvider value={board}>{view()}</BoardProvider>);

describe('a part and its feature (D-F14-5)', () => {
  it('a_part_without_its_feature_makes_no_request', () => {
    const reader = vi.fn();
    const root = inBoard(boardOf(['status'], reader as unknown as Fire['read']), () => (
      <Served feature="usage">
        <p>{words.usage.heading}</p>
      </Served>
    ));
    expect(read(root)).toBe(words.notServed.usage);
    expect(reader).not.toHaveBeenCalled();
  });

  it('draws the part where its feature is named', () => {
    const root = inBoard(boardOf(['usage']), () => (
      <Served feature="usage">
        <p>{words.usage.heading}</p>
      </Served>
    ));
    expect(read(root)).toBe(words.usage.heading);
  });

  it('before_the_status_is_known_nothing_is_said_of_what_is_served', () => {
    const root = inBoard(boardOf(undefined), () => (
      <Served feature="usage">
        <p>{words.usage.heading}</p>
      </Served>
    ));
    expect(read(root)).toBe('');
  });
});

describe('the acts a document offers (D-F14-8, D-F14-9)', () => {
  const asked: Outcome<unknown> = { kind: 'document', document: { op_id: 'op_1' } };

  it('only_offered_acts_are_drawn_in_order', () => {
    const acts = {
      load: { send: () => Promise.resolve(asked) },
      unload: { send: () => Promise.resolve(asked) },
      stop: { send: () => Promise.resolve(asked) }
    };
    const root = draw(() => <Offers offers={['unload', 'remove', 'load', 'never-heard-of']} acts={acts} />);
    // `remove` is offered but this part has no route for it; `stop` has a route but is not offered.
    expect(all(root, 'button').map((button) => button.textContent)).toEqual([words.acts.unload, words.acts.load]);
    const none = draw(() => <Offers offers={[]} acts={acts} />);
    expect(all(none, 'button')).toEqual([]);
    const absent = draw(() => <Offers offers={undefined} acts={acts} />);
    expect(all(absent, 'button')).toEqual([]);
  });

  it('cancel_and_escape_send_nothing_and_give_focus_back', async () => {
    const send = vi.fn(() => Promise.resolve(asked));
    const root = draw(() => (
      <Offers offers={['unload']} acts={{ unload: { confirm: { heading: words.acts.unload, says: <p>{words.models.unloadSays}</p> }, send } }} />
    ));
    const trigger = all(root, 'button').find((button) => button.textContent === words.acts.unload) as HTMLButtonElement;
    const dialog = root.querySelector('dialog') as HTMLDialogElement;
    const buttons = (): HTMLButtonElement[] => all(dialog, 'button') as HTMLButtonElement[];

    trigger.click();
    expect(dialog.open || dialog.hasAttribute('open')).toBe(true);
    // The first button of the dialog does nothing, and has focus.
    expect(buttons()[0]?.textContent).toBe(words.cancel);
    expect(document.activeElement).toBe(buttons()[0]);
    expect(read(dialog)).toContain(words.models.unloadSays);
    buttons()[0]?.click();
    expect(dialog.open || dialog.hasAttribute('open')).toBe(false);
    expect(document.activeElement).toBe(trigger);

    trigger.click();
    dialog.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(dialog.open || dialog.hasAttribute('open')).toBe(false);
    expect(document.activeElement).toBe(trigger);
    expect(send).not.toHaveBeenCalled();

    trigger.click();
    buttons()[1]?.click();
    expect(send).toHaveBeenCalledTimes(1);
  });

  it('an_accepted_act_is_drawn_as_asked', async () => {
    const [answer, setAnswer] = createSignal<(outcome: Outcome<unknown>) => void>();
    const send = (): Promise<Outcome<unknown>> => new Promise((resolve) => setAnswer(() => resolve));
    const root = draw(() => <Offers offers={['load']} acts={{ load: { send } }} />);
    (all(root, 'button')[0] as HTMLButtonElement).click();
    await settled(() => expect(answer()).toBeDefined());
    answer()?.(asked);
    await settled(() => expect(read(root)).toContain(words.asked));
  });

  it('draws a refusal in the words of whoever refused', async () => {
    const refused: Outcome<unknown> = {
      kind: 'refused',
      refusal: { by: 'fire', status: 409, code: 'conflict', reason: 'MODEL_IN_USE', message: 'A slot serves this model.' }
    };
    const root = draw(() => <Offers offers={['load']} acts={{ load: { send: () => Promise.resolve(refused) } }} />);
    (all(root, 'button')[0] as HTMLButtonElement).click();
    await settled(() => expect(read(root)).toContain('MODEL_IN_USE'));
    expect(read(root)).toContain('A slot serves this model.');
  });
});

describe('an alert and where it is dealt with (D-F14-10)', () => {
  it('every_alert_is_drawn_with_its_sentence_and_code, and one of the table opens its place', () => {
    const opened: Place[] = [];
    const root = draw(() => (
      <AlertShown
        alert={{ code: 'PROFILE_CHANGED', sentence: 'The hardware changed.', since: '2026-11-18T01:00:00.000Z' }}
        onPlace={(place) => opened.push(place)}
      />
    ));
    expect(read(root)).toContain('The hardware changed.');
    expect(read(root)).toContain('PROFILE_CHANGED');
    expect(root.querySelector('time')?.getAttribute('datetime')).toBe('2026-11-18T01:00:00.000Z');
    (root.querySelector('button') as HTMLButtonElement).click();
    expect(opened).toEqual([{ area: 'setup' }]);
    const unknown = draw(() => (
      <AlertShown alert={{ code: 'SOMETHING_NEW' as 'KB_EXPIRED', sentence: 'Something new.', since: '2026-11-18T01:00:00.000Z' }} onPlace={() => undefined} />
    ));
    expect(unknown.querySelector('button')).toBeNull();
  });

  it('an_alert_of_the_table_opens_its_place_and_another_opens_nothing', () => {
    expect(placeOf('PROFILE_CHANGED')).toEqual({ area: 'setup' });
    expect(placeOf('MODEL_NOT_SERVED')).toEqual({ page: 'services' });
    expect(placeOf('KB_EXPIRED')).toEqual({ page: 'settings' });
    expect(placeOf('FIRE_UPDATE_AVAILABLE')).toEqual({ page: 'settings' });
    expect(placeOf('ENGINE_UPDATE_AVAILABLE')).toEqual({ area: 'setup' });
    expect(placeOf('SOMETHING_ELSE')).toBeUndefined();
    expect(placeOf('constructor')).toBeUndefined();
  });
});
