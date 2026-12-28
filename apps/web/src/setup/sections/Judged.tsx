// SPDX-License-Identifier: Apache-2.0
// The catalogue judged for this machine (spec F13, D-F13-8, D-F13-24).
//
// The slot, the intent and the model are questions put to Fire, which answers with the ranking a
// plan is made from: `GET /fire/v1/catalog/models`. Asking changes nothing and makes no run. The
// page ranks nothing itself: it sends the three values and draws the answer, with the component
// a run's review is drawn with. The intents, their order and what each means are the server's.

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { Catalog, Ranking } from '../../shared/api/fire-v1.gen';
import { vocabulary } from '../../shared/api/vocabulary.gen';
import { count } from '../../shared/format';
import { meaning, Prose, Shown, Theirs } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';
import { Candidates, filteredCandidate, rankedCandidate, Reasons } from './Candidate';
import { Heading, Section } from './Section';

const w = words.judged;

/** The slots the catalogue's models serve, in the order the catalogue first names each. */
export function slotsOf(catalogue: Outcome<Catalog> | undefined): string[] {
  if (catalogue?.kind !== 'document') return [];
  return [...new Set(catalogue.document.entries.map((entry) => entry.model.slot))];
}

export function RankingShown(props: { ranking: Ranking }): JSX.Element {
  return (
    <>
      <Show when={props.ranking.ranked.length === 0}>
        <div class="notice" data-kind="undecided">
          <p class="lead">{w.nothingRanks({ intent: props.ranking.intent, slot: props.ranking.slot })}</p>
          <p>{w.nothingRanksWhy}</p>
        </div>
      </Show>
      <Show when={props.ranking.problems.length > 0}>
        <p class="lead">{w.problems}</p>
        <Reasons reasons={props.ranking.problems} />
      </Show>
      <Show when={props.ranking.ranked.length > 0}>
        <Heading under={0}>{w.ranked({ n: count(props.ranking.ranked.length) })}</Heading>
        <Candidates list={props.ranking.ranked.map(rankedCandidate)} ordered />
      </Show>
      <Show when={props.ranking.filtered.length > 0}>
        <Heading under={0}>{w.keptOut({ n: count(props.ranking.filtered.length) })}</Heading>
        <Candidates list={props.ranking.filtered.map(filteredCandidate)} />
      </Show>
    </>
  );
}

export function JudgedSection(props: {
  /** Whether this server serves the judged catalogue; `undefined` while its status is being read. */
  served: boolean | undefined;
  catalogue: Outcome<Catalog> | undefined;
  slot: string | undefined;
  intent: string | undefined;
  model: string | undefined;
  onSlot: (slot: string) => void;
  onIntent: (intent: string) => void;
  onModel: (model: string | undefined) => void;
  /** The answer to what is asked; `undefined` while nothing is asked or the answer is on its way. */
  ranking: Outcome<Ranking> | undefined;
}): JSX.Element {
  const models = (): Catalog['entries'] => (props.catalogue?.kind === 'document' ? props.catalogue.document.entries : []);
  const off = (): boolean => props.served !== true;
  return (
    <Section id="pickers" heading={w.heading} intro={w.intro}>
      <Show when={props.served === false}>
        <p class="notice" data-kind="missing">
          <Prose text={w.notServed} />
        </p>
      </Show>
      <p id="pickers-about" class="quiet">
        <Prose text={w.whichMachine} />
      </p>
      <fieldset disabled={off()} aria-describedby="pickers-about">
        <legend>{w.intentLegend}</legend>
        <ul class="choices">
          <For each={vocabulary.Intent}>
            {(entry) => (
              <li>
                <label>
                  <input
                    type="radio"
                    name="intent"
                    value={entry.word}
                    checked={props.intent === entry.word}
                    onChange={() => props.onIntent(entry.word)}
                  />
                  <span class="word" translate="no">
                    {entry.word}
                  </span>
                  <span class="means">
                    {' — '}
                    <Theirs>
                      <Prose text={entry.means} />
                    </Theirs>
                  </span>
                </label>
              </li>
            )}
          </For>
        </ul>
      </fieldset>
      <p class="field">
        <label for="pickers-slot">{w.slotLabel}</label>
        <select
          id="pickers-slot"
          disabled={off() || slotsOf(props.catalogue).length === 0}
          onChange={(event) => props.onSlot(event.currentTarget.value)}
        >
          <For each={slotsOf(props.catalogue)}>
            {(slot) => (
              <option value={slot} selected={props.slot === slot} lang="en">
                {slot} — {meaning('Slot', slot) ?? ''}
              </option>
            )}
          </For>
        </select>
      </p>
      <p class="field">
        <label for="pickers-model">{w.modelLabel}</label>
        <select
          id="pickers-model"
          disabled={off() || models().length === 0}
          onChange={(event) => props.onModel(event.currentTarget.value === '' ? undefined : event.currentTarget.value)}
        >
          <option value="" selected={props.model === undefined}>
            {models().length === 0 ? w.modelNone : w.modelEvery}
          </option>
          <For each={models()}>
            {(entry) => (
              <option value={entry.model.id} selected={props.model === entry.model.id} lang="en">
                {entry.model.title}
              </option>
            )}
          </For>
        </select>
      </p>
      <div aria-live="polite" class="judged">
        <Show when={props.served === true}>
          <Show when={props.intent !== undefined && props.slot !== undefined} fallback={<p class="quiet">{w.pick}</p>}>
            <Shown outcome={props.ranking} empty={(refusal) => (refusal.code === 'kb_not_synced' ? w.empty : undefined)}>
              {(ranking) => <RankingShown ranking={ranking} />}
            </Shown>
          </Show>
        </Show>
      </div>
    </Section>
  );
}
