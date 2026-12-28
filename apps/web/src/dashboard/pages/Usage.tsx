// SPDX-License-Identifier: Apache-2.0
// Usage (spec F14, D-F14-14; F18, D-F18-23): a chart of requests per day, one bar per model, with its table;
// then per day and model, in the document's order, the requests,
// the errors, the tokens engines stated, and the first byte and the generation speed at the quantiles
// the document states — each as written, with a count no engine stated drawn as "not counted" (Fire
// counts no token itself, F11 D-F11-24). Said once, at the top: Fire keeps counts and times only.

import { createResource, For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { Quantiles, UsageDocument } from '../../shared/api/fire-v1.gen';
import { Fact, Facts, Shown, Value } from '../../shared/ui/pieces';
import { Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { Chart, type Line } from '../parts/Chart';
import { DAY_S } from '../parts/series';
import { readable, Served } from '../parts/Served';

const w = words.usage;

/** A count as the document states it, or the words for one no engine stated. */
function Counted(props: { value: number | null | undefined }): JSX.Element {
  return (
    <Show when={props.value !== undefined && props.value !== null} fallback={<span class="quiet">{w.notCounted}</span>}>
      <Value>{String(props.value)}</Value>
    </Show>
  );
}

/** The quantiles the document states for one figure, each named; the words for none. */
function AtQuantiles(props: { value: Quantiles | null | undefined }): JSX.Element {
  return (
    <Show when={props.value} fallback={<span class="quiet">{w.notCounted}</span>}>
      {(quantiles) => (
        <>
          {w.p50} <Value>{String(quantiles().p50)}</Value>
          <Show when={quantiles().p95 !== undefined && quantiles().p95 !== null}>
            {' · '}
            {w.p95} <Value>{String(quantiles().p95)}</Value>
          </Show>
        </>
      )}
    </Show>
  );
}

/**
 * Each day and model of the document, in its order, as a group of facts: side by side where there is room and
 * stacked where there is not, so that a phone's width needs no box of its own to scroll (A-F14-16).
 */
/** Requests per day, one series per model in the order the document first names it (D-F14-14). */
function byModel(usage: UsageDocument): Line[] {
  const models: string[] = [];
  for (const day of usage.days) if (!models.includes(day.model)) models.push(day.model);
  return models.map((model) => ({
    label: model,
    points: usage.days.filter((day) => day.model === model).map((day): [string, number] => [day.date, day.requests]),
    step_s: DAY_S
  }));
}

function UsageDays(props: { usage: UsageDocument }): JSX.Element {
  return (
    <>
      <p class="quiet">{w.kept({ days: String(props.usage.kept_days) })}</p>
      <Show when={props.usage.days.length > 0} fallback={<p>{w.none}</p>}>
        <Chart lines={byModel(props.usage)} unit="count" caption={w.chartCaption} range={w.chartRange({ days: String(props.usage.kept_days) })} bars when={(day) => day} />
        <ol class="plain usage-days" aria-label={w.listLabel}>
          <For each={props.usage.days}>
            {(day) => (
              <li>
                <p class="lead">
                  <Value>{day.date}</Value> · <Value>{day.model}</Value>
                </p>
                <Facts>
                  <Fact label={w.requests}>
                    <Value>{String(day.requests)}</Value>
                  </Fact>
                  <Fact label={w.errors}>
                    <Value>{String(day.errors)}</Value>
                  </Fact>
                  <Fact label={w.promptTokens}>
                    <Counted value={day.prompt_tokens} />
                  </Fact>
                  <Fact label={w.completionTokens}>
                    <Counted value={day.completion_tokens} />
                  </Fact>
                  <Fact label={w.firstByte}>
                    <AtQuantiles value={day.ttft_ms} />
                  </Fact>
                  <Fact label={w.generation}>
                    <AtQuantiles value={day.tg_tps} />
                  </Fact>
                </Facts>
              </li>
            )}
          </For>
        </ol>
      </Show>
    </>
  );
}

export function UsagePage(): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  const [usage] = createResource(
    () => readable(fire.serves, 'usage', fire.reading),
    () => fire.read('/fire/v1/usage')
  );
  return (
    <Section id="usage" heading={w.heading}>
      <p>{w.content}</p>
      <Served feature="usage">
        <Shown outcome={usage()}>{(document) => <UsageDays usage={document} />}</Shown>
      </Served>
    </Section>
  );
}
