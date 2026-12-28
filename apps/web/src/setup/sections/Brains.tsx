// SPDX-License-Identifier: Apache-2.0
// The brains: what `GET /fire/v1/brain` says (spec F13, D-F13-5).
//
// Whether this machine can run a brain is the server's judgement, drawn as it was given — and
// "could not be checked" is one of its three answers, not a gap for the page to fill.

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { BrainList, BrainRow } from '../../shared/api/fire-v1.gen';
import { Fact, Facts, Id, Maybe, Prose, Shown, Term, Theirs, Value, YesNo } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';
import { MinimumShown } from './Minimum';
import { Group, Heading, Section } from './Section';

const w = words.brains;

function onThisMachine(brain: BrainRow): string {
  if (brain.meets_minimum === true) return w.meets;
  if (brain.meets_minimum === false) return w.below;
  return w.unchecked;
}

export function BrainsSection(props: {
  brains: Outcome<BrainList> | undefined;
  /** What a person may do with one brain: the setup's choice of it (D-F13-37). Absent: the list only. */
  choose?: (brain: BrainRow) => JSX.Element;
}): JSX.Element {
  return (
    <Section id="brains" heading={w.heading} intro={w.intro}>
      <Shown outcome={props.brains} empty={(refusal) => (refusal.code === 'kb_not_synced' ? w.empty : undefined)}>
        {(list) => (
          <>
            <Facts>
              <Fact label={w.source}>
                <Value>{list.source}</Value>
              </Fact>
              <Fact label={w.selected}>
                <Show when={list.selected} fallback={w.noSelection}>
                  {(selected) => (
                    <ul class="plain">
                      <li>
                        <Term name="BrainKind" word={selected().kind} />
                      </li>
                      <Show when={selected().brain_id}>
                        {(id) => (
                          <li>
                            {w.brainId}: <Id>{id()}</Id>
                          </li>
                        )}
                      </Show>
                      <Show when={selected().provider}>
                        {(provider) => (
                          <li>
                            {w.provider}: {provider()}
                          </li>
                        )}
                      </Show>
                      <Show when={selected().model}>
                        {(model) => (
                          <li>
                            {w.model}: <Id>{model()}</Id>
                          </li>
                        )}
                      </Show>
                    </ul>
                  )}
                </Show>
              </Fact>
            </Facts>
            <ul class="cards">
              <For each={list.brains}>
                {(brain) => (
                  <li>
                    <Heading>
                      <Theirs>{brain.title}</Theirs>
                    </Heading>
                    <Show when={list.selected?.brain_id === brain.id}>
                      <p class="chosen">
                        <strong>{w.chosenOne}</strong>
                      </p>
                    </Show>
                    <p class="verdict" data-verdict={String(brain.meets_minimum ?? 'unchecked')}>
                      {onThisMachine(brain)}
                    </p>
                    <Facts>
                      <Fact label={w.brainId}>
                        <Id>{brain.id}</Id>
                      </Fact>
                      <Fact label={w.kind}>
                        <Value>{brain.kind}</Value>
                      </Fact>
                      <Fact label={w.minimum}>
                        <MinimumShown brain={brain} />
                      </Fact>
                      <Fact label={w.licence}>
                        <Value>{brain.licence}</Value>
                      </Fact>
                      <Fact label={w.commercial}>
                        <YesNo value={brain.commercial} />
                      </Fact>
                      <Fact label={w.evaluated}>
                        <YesNo value={brain.evaluated} />
                      </Fact>
                      <Fact label={w.limits}>
                        <Maybe value={brain.limits}>
                          {(limits) => (
                            <Theirs>
                              <Prose text={limits} />
                            </Theirs>
                          )}
                        </Maybe>
                      </Fact>
                    </Facts>
                    {props.choose?.(brain)}
                  </li>
                )}
              </For>
            </ul>
            <Show when={list.below_minimum !== undefined && list.below_minimum.length > 0}>
              <Group heading={w.belowMinimum}>
                <ul>
                  <For each={list.below_minimum}>
                    {(id) => (
                      <li>
                        <Id>{id}</Id>
                      </li>
                    )}
                  </For>
                </ul>
              </Group>
            </Show>
          </>
        )}
      </Shown>
    </Section>
  );
}
