// SPDX-License-Identifier: Apache-2.0
// The steps of the setup, as a timeline (spec F13, D-F13-34): every step in order, the one the
// server's words open marked as where the setup is, the ones before it done, each one a button that
// shows it. Where a step stands is said in words, never by colour alone.

import { For, Show, type JSX } from 'solid-js';

import { words } from '../i18n/locale';
import { count } from '../shared/format';
import { STEPS, type Step } from './steps';

/** What a step holds, in a few words the documents give: shown beside a step that is done. */
export type Holds = Partial<Record<Step, JSX.Element>>;

export function Timeline(props: { open: Step; shown: Step; holds: Holds; onShow: (step: Step) => void }): JSX.Element {
  const w = words.steps;
  const at = (step: Step): number => STEPS.indexOf(step);
  const where = (step: Step): string => (step === props.open ? w.current : at(step) < at(props.open) ? w.done : w.toCome);
  return (
    <ol class="timeline">
      <For each={STEPS}>
        {(step) => (
          <li data-step={step} data-where={at(step) < at(props.open) ? 'done' : step === props.open ? 'current' : 'to-come'}>
            <button
              type="button"
              aria-current={step === props.open ? 'step' : undefined}
              aria-pressed={step === props.shown}
              onClick={() => props.onShow(step)}
            >
              <span class="step-name">{w.numbered({ n: count(at(step) + 1), name: w.names[step] })}</span>
              <span class="step-where">{where(step)}</span>
            </button>
            <Show when={at(step) < at(props.open) && props.holds[step]}>
              {(holds) => <span class="step-holds">{holds()}</span>}
            </Show>
          </li>
        )}
      </For>
    </ol>
  );
}
