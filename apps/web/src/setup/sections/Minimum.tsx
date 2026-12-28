// SPDX-License-Identifier: Apache-2.0
// What a brain needs of a machine, from the terms the server gives (spec F13, D-F13-26).
//
// Formatting only. A term is a fact of the machine profile, a comparison and a value. The fact is
// named by the sentence the contract's own schema gives it; a value is given a unit only where
// the fact's path states one (a path that ends in `_bytes` counts bytes). The page keeps no table
// of names, thresholds or units of its own: a fact the contract does not describe is shown by
// its path, and a value whose unit the path does not state is shown as the number it is.

import { For, Show, type JSX } from 'solid-js';

import type { BrainRow, MinimumTerm } from '../../shared/api/fire-v1.gen';
import { facts } from '../../shared/api/vocabulary.gen';
import { figure, size } from '../../shared/format';
import { Id, Maybe, meaning, Theirs } from '../../shared/ui/pieces';
import { common, words } from '../../i18n/locale';

const w = words.minimum;

/** A fact's path with the choice inside its brackets taken out: `storage[state_root].x` is `storage[].x`, chosen by `state_root`. */
export function factOf(path: string): { described: string | undefined; chosenBy: string | undefined } {
  const chosen = /\[([^\]]*)\]/.exec(path)?.[1];
  const sentence = facts[path.replace(/\[[^\]]*\]/g, '[]')];
  return { described: sentence?.replace(/\.$/, ''), chosenBy: chosen === '' ? undefined : chosen };
}

/** A term's value for a person. Only a path that says it counts bytes gives a number a unit. */
function Value(props: { term: MinimumTerm }): JSX.Element {
  const value = (): unknown => props.term.value;
  return (
    <>
      {typeof value() === 'boolean' ? (
        value() === true ? common.yes : common.no
      ) : typeof value() === 'number' ? (
        props.term.fact.endsWith('_bytes') ? (
          <data value={String(value())}>{size(value() as number)}</data>
        ) : (
          figure(value() as number)
        )
      ) : typeof value() === 'string' ? (
        <span translate="no">{value() as string}</span>
      ) : (
        <span class="caveat">{w.cannotDraw}</span>
      )}
    </>
  );
}

export function MinimumShown(props: { brain: BrainRow }): JSX.Element {
  const terms = (): MinimumTerm[] => props.brain.minimum_terms ?? [];
  return (
    <Show when={terms().length > 0} fallback={<Maybe value={props.brain.minimum} />}>
      <ul class="plain minimum">
        <For each={terms()}>
          {(term) => {
            const fact = factOf(term.fact);
            return (
              <li>
                <span class="lead">{fact.described === undefined ? <Id>{term.fact}</Id> : <Theirs>{fact.described}</Theirs>}</span>
                <Show when={fact.chosenBy}>
                  {(chosen) => (
                    <span class="quiet" lang="en">
                      {' '}
                      ({(term.fact.startsWith('storage[') ? meaning('StorageRole', chosen()) : undefined) ?? chosen()})
                    </span>
                  )}
                </Show>
                {': '}
                {w.comparison[term.comparison]} <Value term={term} />{' '}
                <Show when={fact.described !== undefined}>
                  <span class="quiet">
                    <Id>{term.fact}</Id>
                  </span>
                </Show>
              </li>
            );
          }}
        </For>
      </ul>
    </Show>
  );
}
