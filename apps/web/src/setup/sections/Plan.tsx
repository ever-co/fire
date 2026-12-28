// SPDX-License-Identifier: Apache-2.0
// A run's plan, drawn as the server returns it (spec F13, D-F13-6, D-F13-7).
//
// What comes back is `plan.json`: the plan in outline. It does not hold the file's quantisation,
// the memory plan, the other candidates, or the candidates left out and why — those are the
// review's. The page says so and rebuilds none of it: not from the catalogue, not from the
// journal. An estimate shows what its figures rest on before it shows a figure.

import { For, Match, Show, Switch, type JSX } from 'solid-js';

import type { Estimate, GrantOffer, Plan, PlanSlot, PlanStep, PlanTotals, RunRecord, Unverified } from '../../shared/api/fire-v1.gen';
import { count, figure } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Moment, Prose, Size, Term, Theirs, Value } from '../../shared/ui/pieces';
import { common, words } from '../../i18n/locale';
import { Group, Heading } from './Section';

const w = words.plan;

/**
 * The name the contract gives main memory among a plan's devices ("`ram`, or a stable device
 * id"). Every other device is drawn by its id.
 */
const MAIN_MEMORY = 'ram';

/** The metric names F06's spec fixes for a plan's estimate, with the unit each is in. */
const KNOWN_METRICS: Readonly<Record<string, { label: string; unit: string }>> = {
  tg_tps: { label: w.metric.tg_tps, unit: w.tokensPerSecond },
  tg_tps_mid: { label: w.metric.tg_tps_mid, unit: w.tokensPerSecond }
};

/**
 * Whether a plan names a recipe variant. A slot whose engine has no recipe, and a built-in step,
 * have none: the document leaves the member out. A document written before it could be left out
 * holds an empty string there, which names nothing either.
 */
function named(variant: string | null | undefined): variant is string {
  return variant !== undefined && variant !== null && variant !== '';
}

function isRange(value: unknown): value is [number, number] {
  return Array.isArray(value) && value.length === 2 && typeof value[0] === 'number' && typeof value[1] === 'number';
}

/** One figure of an estimate: a value, or a range from its low end to its high end. */
function Figure(props: { value: unknown; unit: string | undefined }): JSX.Element {
  return (
    <Switch fallback={<span class="caveat">{w.cannotDraw}</span>}>
      <Match when={isRange(props.value) && props.value}>
        {(range) => (
          <Show
            when={range()[0] !== range()[1]}
            fallback={
              <>
                {figure(range()[0])} {props.unit}. <span class="caveat">{w.sameEnds}</span>
              </>
            }
          >
            {figure(range()[0])} {w.to} {figure(range()[1])} {props.unit}
          </Show>
        )}
      </Match>
      <Match when={typeof props.value === 'number'}>
        {figure(props.value as number)} {props.unit}
      </Match>
    </Switch>
  );
}

/** The evidence first, in words, then each figure with its unit (D-F13-7). */
export function EstimateShown(props: { estimate: Estimate }): JSX.Element {
  const metrics = (): [string, unknown][] => Object.entries(props.estimate).filter(([name]) => name !== 'level');
  return (
    <div class="estimate" data-level={props.estimate.level}>
      <p class="evidence">
        {w.evidence}: <Term name="EvidenceLevel" word={props.estimate.level} />
      </p>
      <Show when={metrics().length > 0} fallback={<p>{w.noFigures}</p>}>
        <dl class="facts">
          <For each={metrics()}>
            {([name, value]) => (
              <div class="fact">
                <dt>{KNOWN_METRICS[name]?.label ?? <Id>{name}</Id>}</dt>
                <dd>
                  <Figure value={value} unit={KNOWN_METRICS[name]?.unit} />
                  <Show when={KNOWN_METRICS[name] === undefined}>
                    {' '}
                    <span class="caveat">{w.undescribed}</span>
                  </Show>
                </dd>
              </div>
            )}
          </For>
        </dl>
      </Show>
    </div>
  );
}

function Slot(props: { slot: PlanSlot }): JSX.Element {
  const placement = (): [string, PlanSlot['placement'][string]][] => Object.entries(props.slot.placement);
  return (
    <li>
      <Heading under={2}>
        <Value>{props.slot.slot}</Value>
      </Heading>
      <Facts>
        <Fact label={w.model}>
          <Id>{props.slot.model}</Id>
        </Fact>
        <Fact label={w.file}>
          <Id>{props.slot.artifact}</Id>
        </Fact>
        <Fact label={w.engine}>
          <Id>{props.slot.engine}</Id>
        </Fact>
        <Fact label={w.variant}>{named(props.slot.variant) ? <Id>{props.slot.variant}</Id> : w.noVariant}</Fact>
        <Fact label={w.context}>
          <Maybe value={props.slot.context}>
            {(context) => (
              <>
                {count(context)} {w.tokens}
              </>
            )}
          </Maybe>
        </Fact>
        <Fact label={w.memory}>
          <Show when={placement().length > 0} fallback={w.noPlacement}>
            <ul class="plain">
              <For each={placement()}>
                {([device, placed]) => (
                  <li>
                    {device === MAIN_MEMORY ? words.mainMemory : <Id>{device}</Id>}: <Size bytes={placed?.weights_bytes} />{' '}
                    {w.weights}
                    <Show when={placed?.kv_bytes !== null && placed?.kv_bytes !== undefined}>
                      {', '}
                      <Size bytes={placed?.kv_bytes} /> {w.contextCache}
                    </Show>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </Fact>
        <Fact label={w.estimate}>
          <EstimateShown estimate={props.slot.estimate} />
        </Fact>
        <Fact label={w.chosenBy}>
          <Term name="ChosenBy" word={props.slot.chosen_by} />
        </Fact>
        <Fact label={w.why}>
          {props.slot.why === '' ? (
            w.noWhy
          ) : (
            <Theirs>
              <Prose text={props.slot.why} />
            </Theirs>
          )}
        </Fact>
      </Facts>
    </li>
  );
}

/** A variant's provenance in the server's word and sentence, or that the knowledge base states none. */
function ProvenanceShown(props: { left: Unverified }): JSX.Element {
  return (
    <Show when={props.left.provenance} fallback={w.provenanceNotStated}>
      {(word) => <Term name="ProvenanceStatus" word={word()} />}
    </Show>
  );
}

/**
 * One step of a plan: its recipe, its safety class in the server's words, and how it is undone.
 * `left` is the step as a policy's refusal names it, when the policy left it to a person because
 * nobody has verified its variant: the step then says so on itself (D-F13-104).
 */
export function StepShown(props: {
  step: PlanStep;
  grant?: ((offer: GrantOffer) => JSX.Element) | undefined;
  left?: Unverified | undefined;
}): JSX.Element {
  const r = words.reviewCard;
  return (
    <li value={props.step.n}>
      <Heading under={2}>
        {w.step} {count(props.step.n)}
      </Heading>
      <Show when={props.left}>
        {(left) => (
          <div class="notice" data-kind="unverified">
            <p class="lead">{r.policyLeftStep({ variant: <Id>{left().variant}</Id>, recipe: <Id>{left().recipe}</Id> })}</p>
          </div>
        )}
      </Show>
      {/* A step of class S3 says that the system will ask for an administrator, and why, in the review's own words (D-F13-39). */}
      <Show when={props.step.safety === 'S3'}>
        <div class="notice" data-kind="elevated">
          <p class="lead">{r.elevated}</p>
          <Show when={props.step.elevated_because}>
            {(because) => (
              <p class="because">
                <Theirs>{because()}</Theirs>
              </p>
            )}
          </Show>
        </div>
      </Show>
      <Show when={props.step.safety === 'S4'}>
        <div class="notice" data-kind="disrupts">
          <p class="lead">{r.disrupts}</p>
        </div>
      </Show>
      <Show when={props.step.with_grant}>
        {(offer) => (
          <div class="notice" data-kind="grant">
            <p>{r.withGrant({ class: offer().class })}</p>
            <p>
              {r.withGrantVariant} <Id>{offer().variant}</Id>
            </p>
            {props.grant?.(offer())}
          </div>
        )}
      </Show>
      <Facts>
        <Fact label={w.recipe}>
          <Id>{props.step.recipe}</Id>
        </Fact>
        <Fact label={w.variant}>{named(props.step.variant) ? <Id>{props.step.variant}</Id> : w.noVariant}</Fact>
        <Fact label={w.safety}>
          <Term name="SafetyClass" word={props.step.safety} />
        </Fact>
        <Show when={props.left}>
          {(left) => (
            <Fact label={w.provenance}>
              <ProvenanceShown left={left()} />
            </Fact>
          )}
        </Show>
        <Fact label={w.consent}>{props.step.consent.length === 0 ? w.noConsent : <Value>{props.step.consent.join(', ')}</Value>}</Fact>
        <Fact label={w.downloads}>
          <Show when={props.step.downloads.length > 0} fallback={w.noDownloads}>
            <ul class="plain">
              <For each={props.step.downloads}>
                {(download) => (
                  <li>
                    <Id>{download.artifact}</Id>, <Size bytes={download.bytes} />
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </Fact>
        <Fact label={w.undo}>
          <Term name="UndoKind" word={props.step.undo} />
        </Fact>
      </Facts>
    </li>
  );
}

function names(list: string[]): string {
  return list.length === 0 ? common.none : list.join(', ');
}

/** A document's fields, any of which a later version of the contract may leave out or send as null. */
type Loose<T> = { [K in keyof T]?: T[K] | null };

/**
 * A plan's sums. A figure nobody estimated is said to be not estimated, never drawn as nought:
 * where the document leaves it out or sends null, and — until every document does — where the
 * review's own note says that the time and the restarts were not estimated although the totals
 * hold nought. `timeNotEstimated` is that note's sentence.
 */
export function TotalsShown(props: {
  totals: PlanTotals;
  timeNotEstimated?: string | undefined;
  outline?: boolean | undefined;
}): JSX.Element {
  const totals = (): Loose<PlanTotals> => props.totals;
  const unknown = (): JSX.Element => <span class="caveat">{w.notEstimated}</span>;
  const timeKnown = (value: unknown): boolean => props.timeNotEstimated === undefined && value !== null && value !== undefined;
  return (
    <>
      <Show when={props.outline === true}>
        <p class="caveat">{w.totalsCaveat}</p>
      </Show>
      <Show when={props.timeNotEstimated}>
        {(note) => (
          <p class="caveat" lang="en">
            <Prose text={note()} />
          </p>
        )}
      </Show>
      <Facts>
        <Fact label={w.toDownload}>
          <Show when={totals().download_bytes !== null && totals().download_bytes !== undefined} fallback={unknown()}>
            <Size bytes={totals().download_bytes} />
            <Show when={(totals().download_bytes ?? 0) > 0}>
              <div class="quiet">{w.reuseFiles}</div>
            </Show>
          </Show>
        </Fact>
        <Fact label={w.onDisk}>
          <Show when={totals().disk_bytes !== null && totals().disk_bytes !== undefined} fallback={unknown()}>
            <Size bytes={totals().disk_bytes} />
          </Show>
        </Fact>
        <Fact label={w.elevations}>
          <Show when={totals().elevations !== null && totals().elevations !== undefined} fallback={unknown()}>
            {count(totals().elevations ?? 0)}
          </Show>
        </Fact>
        <Fact label={w.reboots}>
          <Show when={timeKnown(totals().reboots)} fallback={unknown()}>
            {count(totals().reboots ?? 0)}
          </Show>
        </Fact>
        <Fact label={w.minutes}>
          <Show when={timeKnown(totals().minutes)} fallback={unknown()}>
            <Figure value={totals().minutes} unit={w.minutesUnit} />
          </Show>
        </Fact>
      </Facts>
    </>
  );
}

/**
 * Where a plan's approval stands, as the plan states it: who approved it and when; else, beside a
 * server that carries runs, "not approved yet" — with "below" where the approval is offered — and
 * M2's read-only sentence beside one that does not (D-F13-81).
 */
export function ApprovalShown(props: { plan: Plan; writes: boolean; offered: boolean }): JSX.Element {
  return (
    <Show when={props.plan.approval} fallback={props.writes ? (props.offered ? w.approveBelow : w.notApprovedYet) : w.notApproved}>
      {(approval) => (
        <>
          {w.approvedBy} <Term name="ApprovedBy" word={approval().by} /> {w.at} <Moment at={approval().at} />
        </>
      )}
    </Show>
  );
}

export function PlanShown(props: { plan: Plan; run: RunRecord | undefined }): JSX.Element {
  const plan = (): Plan => props.plan;
  return (
    <>
      <p class="notice" data-kind="missing">
        <Prose text={w.outline} />
      </p>
      <Facts>
        <Fact label={w.intent}>
          <Term name="Intent" word={plan().intent} />
        </Fact>
        <Fact label={w.release}>{count(plan().kb_release)}</Fact>
        <Fact label={w.approval}>
          <ApprovalShown plan={plan()} writes={false} offered={false} />
        </Fact>
        <Fact label={w.id}>
          <Id>{plan().plan_id}</Id>
        </Fact>
        <Fact label={w.profile}>
          <Id>{plan().profile_hash}</Id>
        </Fact>
      </Facts>

      <Group heading={w.slots} level={4}>
        <Show
          when={plan().slots.length > 0}
          fallback={
            <div class="notice" data-kind="empty">
              <p class="lead">{w.noSlots}</p>
              <Show when={props.run !== undefined && props.run.slots.length > 0}>
                <p>
                  {w.askedFor}: {names(props.run?.slots ?? [])}.
                </p>
              </Show>
              <p>
                <Prose text={w.noSlotsWhy} />
              </p>
            </div>
          }
        >
          <ul class="cards">
            <For each={plan().slots}>{(slot) => <Slot slot={slot} />}</For>
          </ul>
        </Show>
      </Group>

      <Group heading={w.steps} level={4}>
        <Show when={plan().steps.length > 0} fallback={<p>{w.noSteps}</p>}>
          <ol class="cards">
            <For each={plan().steps}>{(step) => <StepShown step={step} />}</For>
          </ol>
        </Show>
      </Group>

      <Group heading={w.totals} level={4}>
        <TotalsShown totals={plan().totals} outline />
      </Group>

      <Group heading={w.residency} level={4}>
        <Facts>
          <Fact label={w.resident}>{names(plan().residency.resident)}</Fact>
          <Fact label={w.onDemand}>{names(plan().residency.on_demand)}</Fact>
          <Show when={plan().residency.idle_unload_s !== null && plan().residency.idle_unload_s !== undefined}>
            <Fact label={w.idleUnload}>{count(plan().residency.idle_unload_s ?? 0)}</Fact>
          </Show>
        </Facts>
      </Group>
    </>
  );
}
