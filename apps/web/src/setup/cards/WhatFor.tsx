// SPDX-License-Identifier: Apache-2.0
// Step 5, what it is for (spec F13, D-F13-38): the intent, the workload, the slot and a model of the
// person's own choosing, asked in the person's words, with Fire's ranking as the live answer beside
// them; and "Plan", which sends exactly those choices — and the device picked on the machine card —
// with an idempotency key made when the button is pressed and kept until Fire has answered.

import { createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import { idempotencyKey } from '../../shared/api/command';
import type { Catalog, Intent, Operation, RunRecord, RunRequest, SetupState, Workload, Workloads } from '../../shared/api/fire-v1.gen';
import { vocabulary } from '../../shared/api/vocabulary.gen';
import { count } from '../../shared/format';
import { Id, Prose, Shown, Theirs, Value } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { RankingShown, slotsOf } from '../sections/Judged';
import { Group, Section } from '../sections/Section';
import { offered } from '../steps';
import { MeasureButton } from './Machine';
import { OperationShown, operationOf } from './Operation';
import { SentShown } from './Sent';

/** What a workload states it needs, each a sentence of its own with the document's figure in it. */
function Needs(props: { workload: Workload }): JSX.Element {
  const w = words.whatFor;
  return (
    <ul class="plain quiet">
      <Show when={props.workload.min_context}>{(tokens) => <li>{w.needsContext({ tokens: count(tokens()) })}</li>}</Show>
      <Show when={props.workload.sequences}>{(n) => <li>{w.needsSequences({ n: count(n()) })}</li>}</Show>
      <Show when={props.workload.requires_tools === true}>
        <li>{w.needsTools}</li>
      </Show>
    </ul>
  );
}

/** The choices of step 5, kept by the page between drawings: what the person picked, and nothing else. */
export interface Choices {
  intent: Intent | undefined;
  workload: string | undefined;
  model: string | undefined;
  /** A hub repository the person typed, which Fire looks up as `--model` does (D-F13-100). */
  hub?: string | undefined;
  /** Whether the review also lists the models nobody here has run that were named here. */
  untested?: boolean | undefined;
}

export function WhatForCard(props: {
  catalogue: Outcome<Catalog> | undefined;
  workloads: Outcome<Workloads> | undefined;
  setup: SetupState | null | undefined;
  choices: Choices;
  onChoices: (choices: Choices) => void;
  device: string | undefined;
  /** The intent of the run being planned, when there is one: the choice until the person makes another. */
  runIntent: Intent | undefined;
  /**
   * Whether Fire ranks a measured machine here: `false` where the server serves the class and it was
   * not worked out from the saved profile, so a ranking would keep every candidate out (D-F13-83).
   */
  measured: boolean;
  /** The operation in hand or the last that ended, for the measurement asked from this card. */
  operation: Operation | null | undefined;
  planLabel?: string;
}): JSX.Element {
  const fire = useFire();
  const w = words.whatFor;
  const planning = command<RunRecord>();
  // The key of one press of "Plan": kept while Fire has not answered, so a request that did not
  // complete is sent again with the same key (D-F12-61), and dropped once it has.
  const [pending, setPending] = createSignal<string>();

  // The workloads, where the server serves them: a server that does not ranks for its default.
  const workloads = (): Workloads | undefined =>
    fire.serves('workloads') === true && props.workloads?.kind === 'document' ? props.workloads.document : undefined;
  const intent = (): Intent | undefined => props.choices.intent ?? props.runIntent;
  const workload = (): string | undefined => props.choices.workload ?? workloads()?.default ?? undefined;
  const slot = (): string | undefined => slotsOf(props.catalogue)[0];
  const models = (): Catalog['entries'] => (props.catalogue?.kind === 'document' ? props.catalogue.document.entries : []);
  const choose = (change: Partial<Choices>): void => props.onChoices({ ...props.choices, ...change });

  const [ranking] = createResource(
    () => {
      const [asksIntent, asksSlot] = [intent(), slot()];
      if (fire.serves('catalog_models') !== true || !props.measured || asksIntent === undefined || asksSlot === undefined) return false;
      return {
        slot: asksSlot,
        intent: asksIntent,
        workload: workloads() === undefined ? undefined : workload(),
        model: props.choices.model,
        // The device the person picked on the machine card, so the ranking is for the card the plan would be made for (D-F13-60).
        device: props.device,
        reading: fire.reading()
      };
    },
    (asked) =>
      fire.read('/fire/v1/catalog/models', {}, { slot: asked.slot, intent: asked.intent, workload: asked.workload, model: asked.model, device: asked.device })
  );

  const plan = (): void => {
    const chosen = intent();
    if (chosen === undefined) return;
    const key = pending() ?? idempotencyKey();
    setPending(key);
    const body: RunRequest = {
      kind: 'setup',
      intent: chosen,
      ...(workloads() !== undefined && workload() !== undefined ? { workload: workload() } : {}),
      // A repository typed wins over a model picked from the list before it; a pick made
      // after it clears it.
      ...(props.choices.hub !== undefined ? { model: props.choices.hub } : props.choices.model === undefined ? {} : { model: props.choices.model }),
      ...(props.choices.untested === true ? { untested: true } : {}),
      ...(props.device === undefined ? {} : { device: props.device })
    };
    void planning.run(() => fire.send('/fire/v1/runs', {}, body, { idempotencyKey: key })).then((outcome) => {
      if (outcome.kind !== 'unreachable') setPending(undefined);
    });
  };

  return (
    <Section id="what-for" heading={w.heading} intro={w.intro}>
      <fieldset>
        <legend>{w.intentLegend}</legend>
        <ul class="choices">
          <For each={vocabulary.Intent}>
            {(entry) => (
              <li>
                <label>
                  <input type="radio" name="intent" value={entry.word} checked={intent() === entry.word} onChange={() => choose({ intent: entry.word })} />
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

      <Show
        when={fire.serves('workloads') === true}
        fallback={
          <fieldset disabled>
            <legend>{w.workloadLegend}</legend>
            <p>{w.workloadsNotServed}</p>
          </fieldset>
        }
      >
        <Shown outcome={props.workloads}>
          {(list) => (
            <fieldset>
              <legend>{w.workloadLegend}</legend>
              <ul class="choices">
                <For each={list.workloads}>
                  {(one) => (
                    <li>
                      <label>
                        <input type="radio" name="workload" value={one.id} checked={workload() === one.id} onChange={() => choose({ workload: one.id })} />
                        <span class="word">
                          <Show when={one.title} fallback={<Id>{one.id}</Id>}>
                            {(title) => <Theirs>{title()}</Theirs>}
                          </Show>
                        </span>
                        <Show when={list.default === one.id}>
                          {' '}
                          <span class="quiet">{w.defaultMark}</span>
                        </Show>
                      </label>
                      <Show when={one.summary} fallback={<p class="quiet">{w.noWords}</p>}>
                        {(summary) => (
                          <p>
                            <Theirs>
                              <Prose text={summary()} />
                            </Theirs>
                          </p>
                        )}
                      </Show>
                      <Needs workload={one} />
                    </li>
                  )}
                </For>
              </ul>
            </fieldset>
          )}
        </Shown>
      </Show>

      <Show when={slot()}>
        {(named) => (
          <p class="quiet">
            {w.slot} <Value>{named()}</Value>
          </p>
        )}
      </Show>

      <p class="field">
        <label for="what-for-model">{w.modelLabel}</label>
        <select
          id="what-for-model"
          disabled={models().length === 0}
          // A model picked from the list clears a repository typed before it: the later
          // choice is the one asked for.
          onChange={(event) => choose({ model: event.currentTarget.value === '' ? undefined : event.currentTarget.value, hub: undefined })}
        >
          <option value="" selected={props.choices.model === undefined}>
            {w.modelNone}
          </option>
          <For each={models()}>
            {(entry) => (
              <option value={entry.model.id} selected={props.choices.model === entry.model.id} lang="en">
                {entry.model.title}
              </option>
            )}
          </For>
        </select>
      </p>
      <p class="field">
        <label for="what-for-hub">{w.hubLabel}</label>
        <input
          id="what-for-hub"
          type="text"
          spellcheck={false}
          autocomplete="off"
          translate="no"
          aria-describedby="what-for-hub-hint"
          value={props.choices.hub ?? ''}
          onChange={(event) => {
            const typed = event.currentTarget.value.trim();
            choose({ hub: typed === '' ? undefined : typed });
          }}
        />
        <span id="what-for-hub-hint" class="quiet">
          {w.hubHint}
        </span>
      </p>
      <p class="field">
        <label>
          <input type="checkbox" checked={props.choices.untested === true} onChange={(event) => choose({ untested: event.currentTarget.checked })} />
          {w.untestedSwitch}
        </label>
      </p>

      <Group heading={w.rankingHeading}>
        <div aria-live="polite" class="judged">
          <Show when={fire.serves('catalog_models') === true} fallback={<p class="quiet">{w.rankingNotServed}</p>}>
            <Show
              when={props.measured}
              fallback={
                <div class="notice" data-kind="missing">
                  <p>{w.measureFirst}</p>
                  <Show
                    when={fire.serves('profile_save') === true}
                    fallback={
                      <p>
                        <Prose text={w.measureNotServed} />
                      </p>
                    }
                  >
                    <MeasureButton operation={props.operation} />
                  </Show>
                  <OperationShown operation={operationOf(props.operation, 'profile_save')} />
                </div>
              }
            >
              <Show when={intent() !== undefined} fallback={<p class="quiet">{w.pick}</p>}>
                <Shown outcome={ranking.loading ? undefined : ranking()} empty={(refusal) => (refusal.code === 'kb_not_synced' ? w.empty : undefined)}>
                  {(answer) => <RankingShown ranking={answer} />}
                </Shown>
              </Show>
            </Show>
          </Show>
        </div>
      </Group>

      <Show when={offered(props.setup, 'plan')}>
        <p class="actions">
          <button type="button" class="primary" disabled={intent() === undefined || planning.state().kind === 'sending'} onClick={plan}>
            {props.planLabel ?? w.plan}
          </button>
        </p>
        <SentShown state={planning.state()} asked={w.asked} />
      </Show>
    </Section>
  );
}
