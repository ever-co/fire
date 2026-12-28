// SPDX-License-Identifier: Apache-2.0
// The live connection: the state of the event stream and what arrived on it (spec F13, D-F13-9,
// D-F13-25).
//
// A run's events are drawn from their types, one sentence each, in the order they arrived; so are
// the `setup` and `operation` events (D-F13-92). An event this page does not know is shown as it was
// sent — its name, its number, and its data as the text the server wrote — and is said to be one
// the page does not know.

import { For, Match, Show, Switch, type JSX } from 'solid-js';

import { asRunEvent } from '../../shared/api/events';
import type { Operation, RunEvent, SetupState } from '../../shared/api/fire-v1.gen';
import type { StreamEvent, StreamState } from '../../shared/api/stream';
import { count, moment, size } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Moment, Refused, Term, Unexpected, Unreachable, Value, YesNo } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';
import { Heading, Section } from './Section';

const w = words.stream;

function At(props: { ms: number }): JSX.Element {
  const iso = (): string => new Date(props.ms).toISOString();
  return <time datetime={iso()}>{moment(iso())}</time>;
}

/** The document an event carries, when it is an object; `undefined` when it cannot be read. */
function dataOf(event: StreamEvent): Record<string, unknown> | undefined {
  try {
    const data: unknown = JSON.parse(event.data);
    return typeof data === 'object' && data !== null && !Array.isArray(data) ? (data as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
}

/** A `setup` event (F12 D-F12-64), as far as its fields have the contract's shape. */
export function asSetupEvent(event: StreamEvent): SetupState | undefined {
  if (event.event !== 'setup') return undefined;
  const data = dataOf(event);
  return data !== undefined && Array.isArray(data['offers']) && data['offers'].every((offer) => typeof offer === 'string') ? (data as SetupState) : undefined;
}

/** An `operation` event (F12 D-F12-62), as far as its fields have the contract's shape. */
export function asOperationEvent(event: StreamEvent): Operation | undefined {
  if (event.event !== 'operation') return undefined;
  const data = dataOf(event);
  const kinds: readonly string[] = ['kb_sync', 'kb_candidates', 'profile_save', 'sign_in', 'undo', 'share', 'update_check', 'update'];
  const states: readonly string[] = ['running', 'succeeded', 'failed'];
  return data !== undefined && kinds.includes(String(data['kind'])) && states.includes(String(data['state'])) ? (data as Operation) : undefined;
}

/** What a `setup` event says: what the setup waits for, and what Fire would take now (D-F13-92). */
function SetupSaid(props: { setup: SetupState }): JSX.Element {
  const e = words.events;
  return (
    <>
      {e.setup}{' '}
      <Show when={props.setup.waiting}>
        {(waiting) => (
          <>
            {e.setupWaits} <Term name="Waiting" word={waiting()} />{' '}
          </>
        )}
      </Show>
      <Show when={props.setup.offers.length > 0} fallback={e.setupOffersNothing}>
        {e.setupOffers} <Value>{props.setup.offers.join(', ')}</Value>.
      </Show>
    </>
  );
}

/** What an `operation` event says: the operation's own sentence, as the setup's cards say it. */
function OperationSaid(props: { operation: Operation }): JSX.Element {
  const o = words.operation;
  return (
    <Switch>
      <Match when={props.operation.state === 'running'}>{o.running[props.operation.kind]}</Match>
      <Match when={props.operation.state === 'succeeded'}>
        {o.succeeded[props.operation.kind]} <Moment at={props.operation.finished} />
      </Match>
      <Match when={props.operation.state === 'failed'}>{o.failed[props.operation.kind]}</Match>
    </Switch>
  );
}

/** What one event of a run says, from its typed fields. */
function Said(props: { event: RunEvent }): JSX.Element {
  const e = words.events;
  return (
    <Switch>
      <Match when={props.event.type === 'state_entered' && props.event}>
        {(event) => (
          <>
            {e.entered} <Term name="RunState" word={event().state} />
          </>
        )}
      </Match>
      <Match when={props.event.type === 'question_asked' && props.event}>
        {(event) => (
          <>
            {e.asked({ slot: event().slot })} <Maybe value={event().question}>{(id) => <Id>{id}</Id>}</Maybe>
          </>
        )}
      </Match>
      <Match when={props.event.type === 'candidate_chosen' && props.event}>
        {(event) => (
          <>
            {e.chosen({ slot: event().slot })} <Id>{event().candidate}</Id>. {e.by} <Term name="ChosenBy" word={event().by} />
          </>
        )}
      </Match>
      <Match when={props.event.type === 'choice_refused' && props.event}>
        {(event) => (
          <>
            {e.refused({ slot: event().slot })} <Id>{event().candidate}</Id>: <Id>{event().code}</Id>
          </>
        )}
      </Match>
      <Match when={props.event.type === 'slot_undecided' && props.event}>
        {(event) => (
          <>
            {e.undecided({ slot: event().slot })} <Id>{event().cause}</Id>
          </>
        )}
      </Match>
      <Match when={props.event.type === 'review_ready' && props.event}>
        {(event) => (
          <>
            {e.reviewReady({ plan: count(event().plan_revision) })} <YesNo value={event().complete} />
          </>
        )}
      </Match>
      <Match when={props.event.type === 'step_started' && props.event}>
        {(event) => (
          <>
            {e.stepStarted({ n: count(event().n) })} <Term name="StepKind" word={event().kind} /> {e.stepOf} <Id>{event().recipe}</Id>{' '}
            <Show when={event().step}>{(step) => <Id>{step()}</Id>}</Show>
          </>
        )}
      </Match>
      <Match when={props.event.type === 'step_finished' && props.event}>
        {(event) => (
          <>
            {e.stepFinished({ n: count(event().n) })} <Term name="StepResult" word={event().result} />{' '}
            <Show when={event().code}>
              {(code) => (
                <>
                  {e.because} <Id>{code()}</Id>
                </>
              )}
            </Show>
          </>
        )}
      </Match>
      <Match when={props.event.type === 'service_state' && props.event}>
        {(event) => (
          <>
            {e.service({ n: count(event().n) })} <Id>{event().service}</Id> {e.serviceIs} <Term name="ServiceState" word={event().state} />
          </>
        )}
      </Match>
      <Match when={props.event.type === 'undo_applied' && props.event}>
        {(event) => <>{event().kept ? e.kept({ record: count(event().undo_ref) }) : e.undone({ record: count(event().undo_ref) })}</>}
      </Match>
      <Match when={props.event.type === 'approved' && props.event}>
        {(event) => (
          <>
            {e.approved({ grant: event().max_class })}{' '}
            <Show when={event().consent.length > 0} fallback={e.noConsent}>
              <Value>{event().consent.join(', ')}</Value>
            </Show>
          </>
        )}
      </Match>
      <Match when={props.event.type === 'elevation_requested' && props.event}>
        {(event) => (
          <>
            {e.elevation({ n: count(event().n) })} <Term name="ElevationPrompt" word={event().prompt} />
          </>
        )}
      </Match>
      <Match when={props.event.type === 'progress' && props.event}>
        {(event) => <>{e.progress({ n: count(event().n), done: size(event().done), total: size(event().total) })}</>}
      </Match>
      <Match when={props.event.type === 'waiting_reboot' && props.event}>
        {(event) => (
          <>
            {e.waitingReboot({ n: count(event().n) })} <Term name="ResumeHook" word={event().hook} />. {e.until}{' '}
            <Term name="RebootUntil" word={event().until} />
          </>
        )}
      </Match>
    </Switch>
  );
}

export function StreamSection(props: { state: StreamState; events: StreamEvent[] }): JSX.Element {
  return (
    <Section id="stream" heading={w.heading} intro={w.intro}>
      <div aria-live="polite" class="stream" data-state={props.state.kind}>
        <Switch>
          <Match when={props.state.kind === 'connecting'}>
            <p class="lead">{w.connecting}</p>
          </Match>
          <Match when={props.state.kind === 'open' && props.state}>
            {(open) => (
              <>
                <p class="lead">{w.open}</p>
                <Facts>
                  <Fact label={w.since}>
                    <At ms={open().openedAt} />
                  </Fact>
                  <Fact label={w.lastSign}>
                    <At ms={open().lastSignAt} />
                  </Fact>
                  <Fact label={w.heartbeat}>{count(open().hello.heartbeat_s)}</Fact>
                  <Fact label={w.lifetime}>{count(open().hello.lifetime_s)}</Fact>
                  <Fact label={w.apiVersion}>{open().hello.api_version}</Fact>
                </Facts>
              </>
            )}
          </Match>
          <Match when={props.state.kind === 'waiting' && props.state}>
            {(waiting) => (
              <>
                <Show
                  when={waiting().why === 'unreachable'}
                  fallback={
                    <Show when={waiting().refusal} fallback={<p class="lead">{w.waiting[waiting().why]}</p>}>
                      {(refusal) => <Refused refusal={refusal()} lead={w.waiting[waiting().why]} />}
                    </Show>
                  }
                >
                  <Unreachable saidBy={waiting().saidBy ?? 'browser'} message={waiting().message} reason={waiting().reason} />
                </Show>
                <p>{w.again({ seconds: count(waiting().againInMs / 1000) })}</p>
              </>
            )}
          </Match>
          <Match when={props.state.kind === 'refused' && props.state}>
            {(refused) => <Refused refusal={refused().refusal} lead={w.refused} />}
          </Match>
          <Match when={props.state.kind === 'unexpected' && props.state}>
            {(unexpected) => (
              <>
                <p class="lead">{w.unexpected}</p>
                <Unexpected status={unexpected().status} />
              </>
            )}
          </Match>
          <Match when={props.state.kind === 'stopped'}>
            <p class="lead">{w.stopped}</p>
          </Match>
        </Switch>
      </div>
      <Heading under={0}>{w.events}</Heading>
      <p class="quiet">{w.noReplay}</p>
      <Show when={props.events.length > 0} fallback={<p class="quiet">{w.noEvents}</p>}>
        <ol class="events">
          <For each={props.events}>
            {(event) => (
              <li>
                <Show
                  when={asRunEvent(event)}
                  fallback={
                    <Switch
                      fallback={
                        <>
                          <p>
                            {w.eventName} <code class="id">{event.event}</code>
                            <Show when={event.id !== null}>
                              {', '}
                              {w.eventId} {event.id}
                            </Show>
                          </p>
                          <p class="quiet">{w.unknownEvent}</p>
                          <pre>{event.data}</pre>
                        </>
                      }
                    >
                      <Match when={asSetupEvent(event)}>
                        {(setup) => (
                          <p>
                            <SetupSaid setup={setup()} />
                          </p>
                        )}
                      </Match>
                      <Match when={asOperationEvent(event)}>
                        {(operation) => (
                          <p>
                            <OperationSaid operation={operation()} />
                          </p>
                        )}
                      </Match>
                    </Switch>
                  }
                >
                  {(known) => (
                    <>
                      <p>
                        <Said event={known()} />
                      </p>
                      <p class="quiet">
                        <Moment at={known().at} /> · <Id>{known().run_id}</Id> · {words.events.line({ seq: count(known().seq) })}
                      </p>
                    </>
                  )}
                </Show>
              </li>
            )}
          </For>
        </ol>
      </Show>
    </Section>
  );
}
