// SPDX-License-Identifier: Apache-2.0
// Step 7, setting up (spec F13, D-F13-41): the run as it is carried, from its events and its
// documents — the states from EXECUTE to PUBLISH with the current one said in words, every action
// of the list with its state and a download's bytes, the administrator's prompt and where it is,
// a restart and what carries the setup on after it, carrying on, and cancelling behind a
// confirmation. The page works out no speed and no time left (Q-F13-16), and draws a command only
// where `offers` names it.

import { createMemo, For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import { asRunEvent } from '../../shared/api/events';
import type { ActionPreview, Review, RunEvent, RunRecord, SetupState } from '../../shared/api/fire-v1.gen';
import type { StreamEvent } from '../../shared/api/stream';
import { count, size } from '../../shared/format';
import { Id, Term } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { Group, Section } from '../sections/Section';
import { offered } from '../steps';
import { SentShown } from './Sent';

/** The states a run is carried through, in the run's order (F09). */
export const CARRIED = ['EXECUTE', 'BENCH', 'TUNE', 'VERIFY', 'PUBLISH'] as const;

/** The states in which an action can be waiting on the system's prompt for an administrator. */
const PROMPTING = ['EXECUTE', 'ROLLING_BACK'];

/**
 * The prompt the run is waiting on: its last `elevation_requested` while no `step_finished` of the
 * same action has followed it, and while the run is in a state that carries actions (D-F13-82).
 */
export function pendingElevation(events: readonly RunEvent[], state: string | undefined): Extract<RunEvent, { type: 'elevation_requested' }> | undefined {
  if (state === undefined || !PROMPTING.includes(state)) return undefined;
  const at = events.findLastIndex((event) => event.type === 'elevation_requested');
  const asked = events[at];
  if (asked?.type !== 'elevation_requested') return undefined;
  const ended = events.slice(at + 1).some((event) => event.type === 'step_finished' && event.n === asked.n);
  return ended ? undefined : asked;
}

/** Where one action stands, as the run's events said it. */
export interface ActionState {
  started: boolean;
  result: string | undefined;
  code: string | undefined;
  done: number | undefined;
  total: number | undefined;
}

/** Every action's state, from the events of one run, in the order they arrived. */
export function actionStates(events: readonly RunEvent[]): Map<number, ActionState> {
  const states = new Map<number, ActionState>();
  const of = (n: number): ActionState => states.get(n) ?? { started: false, result: undefined, code: undefined, done: undefined, total: undefined };
  for (const event of events) {
    if (event.type === 'step_started') states.set(event.n, { ...of(event.n), started: true });
    if (event.type === 'step_finished') states.set(event.n, { ...of(event.n), started: true, result: event.result, code: event.code ?? undefined });
    if (event.type === 'progress') states.set(event.n, { ...of(event.n), started: true, done: event.done, total: event.total });
  }
  return states;
}

/** A dialog that asks before a command, and does nothing when it is closed or `Escape` is pressed. */
export function Confirm(props: { id: string; heading: string; children: JSX.Element; confirm: string; onConfirm: () => void; trigger: string; disabled?: boolean }): JSX.Element {
  let dialog: HTMLDialogElement | undefined;
  let opener: HTMLButtonElement | undefined;
  const close = (): void => {
    if (dialog?.open === true) dialog.close();
    else dialog?.removeAttribute('open');
    opener?.focus();
  };
  return (
    <>
      <p class="actions">
        <button
          ref={(element) => (opener = element)}
          type="button"
          disabled={props.disabled === true}
          onClick={() => {
            if (dialog === undefined) return;
            if (typeof dialog.showModal === 'function') dialog.showModal();
            else dialog.setAttribute('open', '');
            dialog.querySelector('button')?.focus();
          }}
        >
          {props.trigger}
        </button>
      </p>
      <dialog ref={(element) => (dialog = element)} aria-labelledby={props.id} onCancel={() => opener?.focus()}>
        <h2 id={props.id}>{props.heading}</h2>
        {props.children}
        <p class="actions">
          <button
            type="button"
            class="primary"
            onClick={() => {
              close();
              props.onConfirm();
            }}
          >
            {props.confirm}
          </button>
          <button type="button" onClick={close}>
            {words.settingUp.notNow}
          </button>
        </p>
      </dialog>
    </>
  );
}

export function SettingUpCard(props: {
  run: RunRecord | undefined;
  review: Review | undefined;
  setup: SetupState | null | undefined;
  events: readonly StreamEvent[];
}): JSX.Element {
  const fire = useFire();
  const w = words.settingUp;
  const runId = (): string | undefined => props.setup?.run_id ?? undefined;
  const runEvents = createMemo((): RunEvent[] =>
    props.events.flatMap((event) => {
      const one = asRunEvent(event);
      return one !== undefined && one.run_id === runId() ? [one] : [];
    })
  );
  const states = createMemo(() => actionStates(runEvents()));
  const actions = (): ActionPreview[] => (props.review?.actions ?? []).filter((action) => action.step.phase !== 'rollback');
  const asked = (): Extract<RunEvent, { type: 'elevation_requested' }> | undefined => pendingElevation(runEvents(), props.run?.state);
  const waiting = (): Extract<RunEvent, { type: 'waiting_reboot' }> | undefined =>
    runEvents().findLast((event): event is Extract<RunEvent, { type: 'waiting_reboot' }> => event.type === 'waiting_reboot');
  const declined = (): boolean => [...states().values()].some((state) => state.code === 'ELEVATION_DECLINED');
  const other = (): boolean => props.setup?.writer === 'other';
  const resuming = command<RunRecord>();
  const restarting = command<RunRecord>();
  const cancelling = command<RunRecord>();
  // What is said of a "Carry on" Fire took lasts while the run's record says so (D-F13-82): carried,
  // or still waiting for its restart; a run that failed again says it in its own notice.
  const resumed = (): string | null => {
    const state = props.run?.state;
    if (state !== undefined && (CARRIED as readonly string[]).includes(state)) return w.carryingOn;
    return state === 'WAITING_REBOOT' ? w.stillWaits : null;
  };
  const cancelled = (): string | null => (props.run?.state === undefined || ['CANCELLED', 'FAILED', 'DONE'].includes(props.run.state) ? null : w.cancelled);
  const send = (route: '/fire/v1/runs/{run_id}/resume' | '/fire/v1/runs/{run_id}/restart' | '/fire/v1/runs/{run_id}/cancel', into: typeof resuming): void => {
    const id = runId();
    if (id !== undefined) void into.run(() => fire.send(route, { run_id: id }, null));
  };

  return (
    <Section id="setting-up" heading={w.heading}>
      <Show when={props.run}>
        {(run) => (
          <>
            <ol class="run-states">
              <For each={CARRIED}>
                {(state) => (
                  <li aria-current={run().state === state ? 'step' : undefined}>
                    <Term name="RunState" word={state} />
                    <Show when={run().state === state}>
                      {' '}
                      <strong>{w.here}</strong>
                    </Show>
                  </li>
                )}
              </For>
            </ol>
            <Show when={!CARRIED.includes(run().state as (typeof CARRIED)[number])}>
              <p>
                {w.state} <Term name="RunState" word={run().state} />
              </p>
            </Show>
          </>
        )}
      </Show>

      <Show when={props.run?.state === 'FAILED' || props.run?.state === 'CANCELLED' ? props.run.state : undefined}>
        {(state) => (
          <div class="notice" data-kind="refused" role="alert">
            <p class="lead">{w.stopped}</p>
            <p>
              <Term name="RunState" word={state()} />
            </p>
          </div>
        )}
      </Show>

      <Show when={other()}>
        <p class="notice" data-kind="missing">
          {w.otherWriter}
        </p>
      </Show>

      <Show when={asked()}>
        {(event) => (
          <div class="notice" data-kind="elevated" role="alert">
            <p class="lead">{w.elevation({ n: count(event().n) })}</p>
            <p>
              <Term name="ElevationPrompt" word={event().prompt} />
            </p>
            <p>{w.noPassword}</p>
          </div>
        )}
      </Show>

      <Show when={declined()}>
        <p class="notice" data-kind="refused">
          {w.declined}
        </p>
      </Show>

      <Show when={props.run?.state === 'WAITING_REBOOT'}>
        <Group heading={w.restartHeading}>
          <p>{w.restartNeeded}</p>
          <Show when={waiting()}>
            {(event) => (
              <>
                <p>
                  <Term name="ResumeHook" word={event().hook} />
                </p>
                <p>
                  {w.until} <Term name="RebootUntil" word={event().until} />
                </p>
              </>
            )}
          </Show>
          <p>{w.pageCloses}</p>
          <Show when={offered(props.setup, 'restart') && !other()}>
            <Confirm id="restart-confirm" heading={w.restartConfirm} trigger={w.restartNow} confirm={w.restartNow} onConfirm={() => send('/fire/v1/runs/{run_id}/restart', restarting)}>
              <p>{w.restartWhat}</p>
            </Confirm>
            <SentShown state={restarting.state()} />
          </Show>
        </Group>
      </Show>

      <Group heading={w.actionsHeading}>
        <ol class="actions-list">
          <For each={actions()}>
            {(action) => {
              const state = (): ActionState | undefined => states().get(action.n);
              return (
                <li value={action.n}>
                  <span class="lead">{w.action({ n: count(action.n) })}</span> <Term name="StepKind" word={action.kind} />:{' '}
                  <Show when={state()} fallback={w.waiting}>
                    {(now) => (
                      <>
                        <Show when={now().result} fallback={w.started}>
                          {(result) => <Term name="StepResult" word={result()} />}
                        </Show>
                        <Show when={now().code}>
                          {(code) => (
                            <>
                              {' '}
                              <Id>{code()}</Id>
                            </>
                          )}
                        </Show>
                        <Show when={now().result === undefined && now().total !== undefined}>
                          <span class="download">
                            <progress value={now().done ?? 0} max={now().total ?? 0} aria-label={w.downloading({ n: count(action.n) })} />{' '}
                            {w.bytesOf({ done: size(now().done ?? 0), total: size(now().total ?? 0) })}
                          </span>
                        </Show>
                      </>
                    )}
                  </Show>
                </li>
              );
            }}
          </For>
        </ol>
      </Group>

      <Show when={!other()}>
        <Show when={offered(props.setup, 'resume')}>
          <p class="actions">
            <button type="button" disabled={resuming.state().kind === 'sending'} onClick={() => send('/fire/v1/runs/{run_id}/resume', resuming)}>
              {w.carryOn}
            </button>
          </p>
          <SentShown state={resuming.state()} asked={resumed()} />
        </Show>
        <Show when={offered(props.setup, 'cancel')}>
          <Confirm id="cancel-confirm" heading={w.cancelConfirm} trigger={w.cancel} confirm={w.cancel} onConfirm={() => send('/fire/v1/runs/{run_id}/cancel', cancelling)}>
            <p>{w.cancelWhat}</p>
          </Confirm>
          <SentShown state={cancelling.state()} asked={cancelled()} />
        </Show>
      </Show>
    </Section>
  );
}
