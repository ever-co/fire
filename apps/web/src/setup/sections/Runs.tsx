// SPDX-License-Identifier: Apache-2.0
// The runs, and one run opened: its record, its plan and the newest lines of its journal (spec
// F13, D-F13-5). The runs are listed in the server's own order; which one is open is the only
// thing this part keeps.

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { Intent, JournalRecord, Plan, Review, RunJournal, RunList, RunRecord } from '../../shared/api/fire-v1.gen';
import { count, figure } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Moment, Prose, Shown, Term, Value, YesNo } from '../../shared/ui/pieces';
import { common, words } from '../../i18n/locale';
import { PlanShown } from './Plan';
import { ReviewShown } from './Review';
import { Group, Heading, Section } from './Section';

const w = words.runs;

function Record(props: { run: RunRecord }): JSX.Element {
  return (
    <Facts>
      <Fact label={w.id}>
        <Id>{props.run.run_id}</Id>
      </Fact>
      <Fact label={w.kind}>
        <Term name="RunKind" word={props.run.kind} />
      </Fact>
      <Fact label={w.intent}>
        <Show when={props.run.intent} fallback={w.noIntent}>
          {(intent) => <Term name="Intent" word={intent()} />}
        </Show>
      </Fact>
      <Fact label={w.slots}>{props.run.slots.length === 0 ? common.none : <Value>{props.run.slots.join(', ')}</Value>}</Fact>
      <Fact label={w.state}>
        <Term name="RunState" word={props.run.state} />
      </Fact>
      <Fact label={w.status}>
        <Term name="RunStatus" word={props.run.status} />
      </Fact>
      <Fact label={w.created}>
        <Moment at={props.run.created} />
      </Fact>
      <Fact label={w.updated}>
        <Moment at={props.run.updated} />
      </Fact>
      <Fact label={w.finished}>
        <Show when={props.run.finished} fallback={w.notFinished}>
          {(finished) => <Moment at={finished()} />}
        </Show>
      </Fact>
      <Fact label={w.planRevision}>{count(props.run.plan_revision)}</Fact>
      <Fact label={w.risky}>
        <Term name="RiskySteps" word={props.run.policy.risky_steps} />
      </Fact>
      <Fact label={w.reboot}>
        <Term name="RebootPolicy" word={props.run.policy.reboot} />
      </Fact>
    </Facts>
  );
}

/**
 * One named output of a journal record, for a person. A number is formatted on purpose, never
 * printed back as it happened to parse; anything that is not a plain value is only counted.
 */
function Output(props: { name: string; value: unknown }): JSX.Element {
  const value = (): unknown => props.value;
  return (
    <li>
      <Id>{props.name}</Id>:{' '}
      {typeof value() === 'string' ? (
        <Value>{value() as string}</Value>
      ) : typeof value() === 'number' ? (
        figure(value() as number)
      ) : typeof value() === 'boolean' ? (
        <YesNo value={value() as boolean} />
      ) : (
        <span class="quiet">{words.journal.more}</span>
      )}
    </li>
  );
}

function Line(props: { record: JournalRecord }): JSX.Element {
  const j = words.journal;
  const outputs = (): [string, unknown][] => Object.entries(props.record.outputs ?? {});
  return (
    <li value={props.record.seq}>
      <p>
        <Moment at={props.record.at} /> · <Term name="JournalKind" word={props.record.kind} />
      </p>
      <Show when={props.record.transition}>
        {(transition) => (
          <p>
            {j.from} <Id>{transition().from}</Id> {j.to} <Id>{transition().to}</Id>
          </p>
        )}
      </Show>
      <Show when={props.record.message}>{(message) => <p lang="en">{message()}</p>}</Show>
      <Show when={props.record.duration_ms !== null && props.record.duration_ms !== undefined}>
        <p class="quiet">
          {j.took} {count(props.record.duration_ms ?? 0)} {j.milliseconds}
        </p>
      </Show>
      <Show when={outputs().length > 0}>
        <p class="quiet">{j.recorded}:</p>
        <ul class="plain">
          <For each={outputs()}>{([name, value]) => <Output name={name} value={value} />}</For>
        </ul>
      </Show>
    </li>
  );
}

function Journal(props: { journal: RunJournal }): JSX.Element {
  const j = words.journal;
  return (
    <details>
      <summary>{j.heading}</summary>
      <Show when={props.journal.records.length > 0} fallback={<p>{j.empty}</p>}>
        <p>{j.showing({ shown: count(props.journal.records.length), total: count(props.journal.total) })}</p>
        <ol class="journal">
          <For each={props.journal.records}>{(record) => <Line record={record} />}</For>
        </ol>
      </Show>
    </details>
  );
}

export function RunsSection(props: {
  runs: Outcome<RunList> | undefined;
  /** The run that is open, or `undefined` when there is none. */
  openRun: string | undefined;
  onOpen: (runId: string) => void;
  run: Outcome<RunRecord> | undefined;
  plan: Outcome<Plan> | undefined;
  /** The run's review. Where there is none, the plan is drawn in outline instead. */
  review?: Outcome<Review> | undefined;
  journal: Outcome<RunJournal> | undefined;
  /** Asks the judged catalogue for another intent: the way out of a plan nothing was chosen for. */
  onIntent?: ((intent: Intent) => void) | undefined;
}): JSX.Element {
  const review = (): Review | undefined => (props.review?.kind === 'document' ? props.review.document : undefined);
  const record = (): RunRecord | undefined => (props.run?.kind === 'document' ? props.run.document : undefined);
  return (
    <Section id="plan" heading={w.heading} intro={w.intro}>
      <Shown outcome={props.runs}>
        {(list) => (
          <Show
            when={list.runs.length > 0}
            fallback={
              <p class="notice" data-kind="empty">
                <Prose text={w.empty} />
              </p>
            }
          >
            <Heading under={0} id="runs-list">{w.choose}</Heading>
            <ol class="runs" aria-labelledby="runs-list">
              <For each={list.runs}>
                {(run) => (
                  <li>
                    <button
                      type="button"
                      aria-pressed={props.openRun === run.run_id}
                      onClick={() => props.onOpen(run.run_id)}
                    >
                      <span class="run-when">
                        <Moment at={run.created} />
                      </span>
                      <span class="run-what" translate="no">
                        {run.kind}
                        {', '}
                        <Maybe value={run.intent} />
                        {', '}
                        {run.state}
                      </span>
                      <span class="run-id">
                        <Id>{run.run_id}</Id>
                      </span>
                      <span class="run-open">{props.openRun === run.run_id ? w.isOpen : w.open}</span>
                    </button>
                  </li>
                )}
              </For>
            </ol>

            <Show when={props.openRun !== undefined}>
              <div aria-live="polite">
                <Group heading={w.record}>
                  <Shown outcome={props.run}>{(run) => <Record run={run} />}</Shown>
                </Group>
                <Group heading={words.plan.heading}>
                  <Show
                    when={review()}
                    fallback={
                      <Shown
                        outcome={props.plan}
                        empty={(refusal) => (refusal.code === 'not_found' ? words.plan.none : undefined)}
                      >
                        {(plan) => <PlanShown plan={plan} run={record()} />}
                      </Shown>
                    }
                  >
                    {(document) => <ReviewShown review={document()} onIntent={props.onIntent} />}
                  </Show>
                </Group>
                <Shown outcome={props.journal}>{(journal) => <Journal journal={journal} />}</Shown>
              </div>
            </Show>
          </Show>
        )}
      </Shown>
    </Section>
  );
}
