// SPDX-License-Identifier: Apache-2.0
// A row of buttons from a document's `offers` (spec F14, D-F14-8).
//
// A button exists for exactly the acts the document offers, in the document's order, and only
// where the page knows the route of the act; an act that is not offered is not drawn, never drawn
// disabled with a reason the page made up. A press sends one route of the generated table, behind
// a confirmation where D-F14-9 asks for one; an accepted act is drawn as asked (`202` is "asked",
// not "done") until the server's events and documents say what came of it.

import { For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import { SentShown } from '../../setup/cards/Sent';
import { command } from '../../setup/fire';
import { Confirm } from './Confirm';

/** The acts a document may offer, by the word it offers them with. */
export type ActWord = keyof typeof words.acts;

export interface Act {
  /** What the confirmation says, with the object's name. Absent: the act takes nothing away and is not confirmed. */
  confirm?: { heading: string; says: JSX.Element } | undefined;
  /** Sends the act's route, with values the document carries and the person chose. */
  send: () => Promise<Outcome<unknown>>;
}

const isAct = (word: string): word is ActWord => Object.hasOwn(words.acts, word);

export function Offers(props: { offers: readonly string[] | null | undefined; acts: Partial<Record<ActWord, Act>> }): JSX.Element {
  const sent = command<unknown>();
  const drawn = (): ActWord[] => (props.offers ?? []).filter((word): word is ActWord => isAct(word) && props.acts[word] !== undefined);
  const press = (act: Act): void => void sent.run(act.send);
  return (
    <Show when={drawn().length > 0}>
      <p class="actions offers">
        <For each={drawn()}>
          {(word) => {
            const act = props.acts[word] as Act;
            return (
              <Show
                when={act.confirm}
                fallback={
                  <button type="button" data-offer={word} disabled={sent.state().kind === 'sending'} onClick={() => press(act)}>
                    {words.acts[word]}
                  </button>
                }
              >
                {(confirm) => (
                  <Confirm trigger={words.acts[word]} heading={confirm().heading} confirm={words.acts[word]} disabled={sent.state().kind === 'sending'} onConfirm={() => press(act)}>
                    {confirm().says}
                  </Confirm>
                )}
              </Show>
            );
          }}
        </For>
      </p>
      <SentShown state={sent.state()} asked={words.asked} />
    </Show>
  );
}
