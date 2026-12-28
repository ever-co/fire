// SPDX-License-Identifier: Apache-2.0
// Step 6, the review (spec F13, D-F13-39, D-F13-40, D-F13-47; D-F13-38 for a pick): the plan as the
// review states it — every step that needs an administrator and why, in the review's words; a
// wider grant offered as a new plan; an action that cannot be undone said so in words — and one
// approval form under it, with nothing ticked, whose confirmation counts what the review states.
// "Approve and set up" sends the plan's digest as `GET …/plan` gave it, the ticked flags and the
// restart choice: nothing else. A refusal is drawn as Fire said it, and nothing is assumed approved.

import { createMemo, createSignal, For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import { idempotencyKey } from '../../shared/api/command';
import type { AlternateNeed, ConsentFlag, GrantOffer, Intent, PickRequest, Plan, Reboot, Review, RunJournal, RunRecord, RunRequest, SetupState } from '../../shared/api/fire-v1.gen';
import { vocabulary } from '../../shared/api/vocabulary.gen';
import { count } from '../../shared/format';
import { Fact, Facts, Id, Shown, Size, Term, Value, YesNo } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import type { CandidateDrawn } from '../sections/Candidate';
import { ApprovalShown } from '../sections/Plan';
import { ReviewShown } from '../sections/Review';
import { Group, Section } from '../sections/Section';
import { offered } from '../steps';
import { pendingQuestion, QuestionCard } from './Question';
import { SentShown } from './Sent';

/** The flags the approval asks for: the review's own list, or — until it carries one — the actions' flags, collected here. */
export function consentsOf(review: Review): { flag: ConsentFlag; actions: number[]; alternates: AlternateNeed[]; collected: boolean }[] {
  if (review.consents !== undefined && review.consents !== null) {
    return review.consents.map((need) => ({ flag: need.flag, actions: need.actions, alternates: need.alternates ?? [], collected: false }));
  }
  const flags = new Map<ConsentFlag, number[]>();
  for (const action of review.actions ?? []) {
    for (const flag of action.consent) flags.set(flag, [...(flags.get(flag) ?? []), action.n]);
  }
  return vocabulary.ConsentFlag.flatMap((entry) => {
    const actions = flags.get(entry.word);
    return actions === undefined ? [] : [{ flag: entry.word, actions, alternates: [], collected: true }];
  });
}

/** What the run that is being reviewed asked for: the intent, the workload and the model, copied from its record. */
export function askedOf(run: RunRecord | undefined, review: Review): Pick<RunRequest, 'intent' | 'workload' | 'model' | 'device'> {
  const constraint = (name: string): string | undefined => {
    const value = run?.constraints[name];
    return typeof value === 'string' ? value : undefined;
  };
  const [workload, model, device] = [constraint('workload'), constraint('model'), constraint('device')];
  return {
    intent: run?.intent ?? review.intent,
    ...(workload === undefined ? {} : { workload }),
    ...(model === undefined ? {} : { model }),
    ...(device === undefined ? {} : { device })
  };
}

/**
 * The model a person chose on this plan, for a plan made again from it (D-F13-101): a new plan is a
 * new run, and Fire plans it from what the request says, so a choice the request does not name is
 * gone. Carried where the review holds one slot and its choice is the person's; a plan of several
 * slots takes one model in its request, which cannot say which slot it is for.
 */
export function pickedOf(review: Review): Pick<RunRequest, 'model'> {
  const [slot, ...more] = review.slots;
  const model = slot?.chosen_by === 'user' ? slot.chosen?.candidate.model : undefined;
  return more.length === 0 && model !== undefined ? { model } : {};
}

/** The approval form and its confirmation (D-F13-40). */
function Approval(props: { review: Review; plan: Plan; runId: string }): JSX.Element {
  const fire = useFire();
  const w = words.reviewCard;
  const consents = createMemo(() => consentsOf(props.review));
  const [ticked, setTicked] = createSignal<ConsentFlag[]>([]);
  const restarts = (): number | null | undefined => props.review.totals.reboots;
  const [reboot, setReboot] = createSignal<Reboot>('later');
  const approving = command<RunRecord>();
  let dialog: HTMLDialogElement | undefined;
  let opener: HTMLButtonElement | undefined;
  const allTicked = (): boolean => consents().every((need) => ticked().includes(need.flag));
  /** The consents still to be ticked, in the review's order (D-F13-95). */
  const unticked = (): ConsentFlag[] => consents().flatMap((need) => (ticked().includes(need.flag) ? [] : [need.flag]));
  // The list changed under the person: the review is read again (every command reads again) and the page says so.
  const refusedFor = (): string | null => {
    const state = approving.state();
    return state.kind === 'failed' && state.outcome.kind === 'refused' ? state.outcome.refusal.reason : null;
  };
  const irreversible = (): number => (props.review.actions ?? []).filter((action) => action.undo === 'irreversible').length;
  const close = (): void => {
    if (dialog?.open === true) dialog.close();
    opener?.focus();
  };
  const open = (): void => {
    if (dialog === undefined) return;
    if (typeof dialog.showModal === 'function') dialog.showModal();
    else dialog.setAttribute('open', '');
    dialog.querySelector('button')?.focus();
  };
  const approve = (): void => {
    const digest = props.plan.actions_sha256;
    if (digest === undefined || digest === null) return;
    close();
    // In the vocabulary's order, so the same choice is the same body.
    const consent = vocabulary.ConsentFlag.map((entry) => entry.word).filter((flag) => ticked().includes(flag));
    void approving.run(() =>
      fire.send('/fire/v1/runs/{run_id}/approval', { run_id: props.runId }, { actions_sha256: digest, consent, reboot: restarts() ? reboot() : 'later' })
    );
  };
  return (
    <Group heading={w.approvalHeading}>
      <form class="approval" onSubmit={(event) => event.preventDefault()}>
        <p>
          <Show when={props.review.grant} fallback={w.grantNotStated}>
            {(grant) => (
              <>
                {w.grantIs} <Term name="SafetyClass" word={grant()} />
              </>
            )}
          </Show>
        </p>
        <Show when={consents().length > 0}>
          <fieldset>
            <legend>{w.consentLegend}</legend>
            <Show when={consents().some((need) => need.collected)}>
              <p class="quiet">{w.consentsCollected}</p>
            </Show>
            <ul class="choices">
              <For each={consents()}>
                {(need) => (
                  <li>
                    <label>
                      <input
                        type="checkbox"
                        name="consent"
                        value={need.flag}
                        checked={ticked().includes(need.flag)}
                        onChange={(event) =>
                          setTicked((now) => (event.currentTarget.checked ? [...now, need.flag] : now.filter((flag) => flag !== need.flag)))
                        }
                      />
                      <Term name="ConsentFlag" word={need.flag} />
                    </label>
                    <Show when={need.actions.length > 0}>
                      <p class="quiet">{w.neededBy({ actions: need.actions.map((n) => count(n)).join(', ') })}</p>
                    </Show>
                    {/* An alternate a failed step would switch to needs it too: the review says which (D-F13-40). */}
                    <For each={need.alternates}>
                      {(alternate) => (
                        <p class="quiet">
                          {w.neededByAlternate({ actions: alternate.actions.map((n) => count(n)).join(', ') })}{' '}
                          <Id>{`${alternate.recipe}#${alternate.step}`}</Id> → <Id>{alternate.alt}</Id>
                        </p>
                      )}
                    </For>
                  </li>
                )}
              </For>
            </ul>
          </fieldset>
        </Show>
        <Show when={(restarts() ?? 0) > 0}>
          <fieldset>
            <legend>{w.restartLegend}</legend>
            <ul class="choices">
              <li>
                <label>
                  <input type="radio" name="reboot" value="later" checked={reboot() === 'later'} onChange={() => setReboot('later')} />
                  {w.restartLater}
                </label>
              </li>
              <Show when={props.review.grant === 'S4'}>
                <li>
                  <label>
                    <input type="radio" name="reboot" value="now" checked={reboot() === 'now'} onChange={() => setReboot('now')} />
                    {w.restartNow}
                  </label>
                </li>
              </Show>
            </ul>
          </fieldset>
        </Show>
        <Show when={props.plan.actions_sha256} fallback={<p class="quiet">{w.noDigest}</p>}>
          <p class="actions">
            <button
              ref={(element) => (opener = element)}
              type="button"
              class="primary"
              disabled={!allTicked() || approving.state().kind === 'sending'}
              aria-describedby={allTicked() ? undefined : 'approve-waits'}
              onClick={open}
            >
              {w.approve}
            </button>
            {/* A disabled button says nothing when pressed: why it waits is said beside it (D-F13-95). */}
            <Show when={!allTicked()}>
              <span id="approve-waits" class="quiet">
                {w.tickFirst({
                  consents: (
                    <For each={unticked()}>
                      {(flag, at) => (
                        <>
                          {at() > 0 ? ', ' : ''}
                          <Value>{flag}</Value>
                        </>
                      )}
                    </For>
                  )
                })}
              </span>
            </Show>
          </p>
        </Show>
      </form>
      <dialog ref={(element) => (dialog = element)} aria-labelledby="approval-confirm" onCancel={() => opener?.focus()}>
        <h2 id="approval-confirm">{w.confirmHeading}</h2>
        <ul>
          <li>
            {w.confirmDownload} <Size bytes={props.review.totals.download_bytes} />
            <Show when={props.review.totals.download_bytes > 0}>
              <div class="quiet">{words.plan.reuseFiles}</div>
            </Show>
          </li>
          <li>{w.confirmPrompts({ n: count(props.review.totals.elevations) })}</li>
          <li>
            <Show when={restarts() !== null && restarts() !== undefined} fallback={w.confirmRestartsUnknown}>
              {w.confirmRestarts({ n: count(restarts() ?? 0) })}
            </Show>
          </li>
          <li>{w.confirmIrreversible({ n: count(irreversible()) })}</li>
        </ul>
        <p class="actions">
          <button type="button" class="primary" onClick={approve}>
            {w.approveAndSetUp}
          </button>
          <button type="button" onClick={close}>
            {w.notYet}
          </button>
        </p>
      </dialog>
      <SentShown state={approving.state()} asked={w.approved} />
      <Show when={refusedFor() === 'ACTIONS_CHANGED'}>
        <p class="notice" data-kind="missing">
          {w.actionsChanged}
        </p>
      </Show>
    </Group>
  );
}

/** What was sent to the brain, from the journal's brain lines, read when the section is opened (D-F13-47). */
export function SentToBrain(props: { journal: Outcome<RunJournal> | undefined }): JSX.Element {
  const w = words.reviewCard;
  const calls = (): RunJournal['records'] => (props.journal?.kind === 'document' ? props.journal.document.records.filter((record) => record.kind === 'brain') : []);
  const field = (record: RunJournal['records'][number], name: string): unknown => record.brain?.[name];
  return (
    <details class="sent-to-brain">
      <summary>{w.sentToBrain}</summary>
      <Shown outcome={props.journal}>
        {() => (
          <Show when={calls().length > 0} fallback={<p>{w.nothingSent}</p>}>
            <ol>
              <For each={calls()}>
                {(record) => (
                  <li>
                    <Facts>
                      <Fact label={w.brainKind}>
                        <Term name="BrainKind" word={typeof field(record, 'kind') === 'string' ? (field(record, 'kind') as string) : null} />
                      </Fact>
                      <Fact label={w.stage}>
                        <Value>{String(field(record, 'purpose') ?? record.state)}</Value>
                      </Fact>
                      <Fact label={w.tokens}>{typeof field(record, 'tokens') === 'number' ? count(field(record, 'tokens') as number) : words.plan.notEstimated}</Fact>
                      <Fact label={w.leftMachine}>
                        <YesNo value={typeof field(record, 'leaves_machine') === 'boolean' ? (field(record, 'leaves_machine') as boolean) : null} />
                      </Fact>
                    </Facts>
                  </li>
                )}
              </For>
            </ol>
          </Show>
        )}
      </Shown>
    </details>
  );
}

export function ReviewCard(props: {
  review: Outcome<Review> | undefined;
  plan: Outcome<Plan> | undefined;
  run: RunRecord | undefined;
  journal: Outcome<RunJournal> | undefined;
  setup: SetupState | null | undefined;
  /** The choices of step 5, for "Plan again". */
  intent: Intent | undefined;
  workload: string | undefined;
  model: string | undefined;
}): JSX.Element {
  const fire = useFire();
  const w = words.reviewCard;
  const picking = command<RunRecord>();
  const planning = command<RunRecord>();
  const [pending, setPending] = createSignal<string>();
  const runId = (): string | undefined => props.setup?.run_id ?? undefined;

  // A new plan — at a wider grant, or with other choices — is a new run with a key of its own (D-F13-39).
  const planAgain = (body: RunRequest): void => {
    const key = pending() ?? idempotencyKey();
    setPending(key);
    void planning.run(() => fire.send('/fire/v1/runs', {}, body, { idempotencyKey: key })).then((outcome) => {
      if (outcome.kind !== 'unreachable') setPending(undefined);
    });
  };
  const grant = (review: Review) => (offer: GrantOffer): JSX.Element => (
    <Show when={offered(props.setup, 'plan') && offer.class !== 'S0' && offer.class !== 'S1'}>
      <p class="actions">
        <button
          type="button"
          disabled={planning.state().kind === 'sending'}
          onClick={() =>
            planAgain({ kind: 'setup', ...askedOf(props.run, review), ...pickedOf(review), max_class: offer.class as RunRequest['max_class'] & string })
          }
        >
          {w.planWithGrant}
        </button>
      </p>
    </Show>
  );
  const pick = (slot: string, one: CandidateDrawn): JSX.Element => (
    <Show when={offered(props.setup, 'pick') && runId()}>
      {(id) => (
        <p class="actions">
          <button
            type="button"
            disabled={picking.state().kind === 'sending'}
            // Named with its model, as one sentence: every candidate has this button, and a name put
            // together from the button's text and a hidden piece was read with a gap before the colon.
            aria-label={w.pickNamed({ model: one.candidate.model })}
            onClick={() => void picking.run(() => fire.send('/fire/v1/runs/{run_id}/picks', { run_id: id() }, { slot: slot as PickRequest['slot'], model: one.candidate.model }))}
          >
            {w.pick}
          </button>
        </p>
      )}
    </Show>
  );

  // A run that waits on its question has no review yet: the question is what the person reads.
  const asking = (): boolean => pendingQuestion(props.journal) !== undefined && props.review?.kind !== 'document';
  // The checkpoint may stop before EXECUTE, without a state change. Only Fire's
  // journal can distinguish that from an approval still being processed (F09 D-F09-162).
  const returned = createMemo(() => {
    if (props.run?.state !== 'REVIEW' || props.run.run_id !== runId() || props.journal?.kind !== 'document') return undefined;
    return props.journal.document.records.find(
      (line) => line.run_id === runId() && line.kind === 'note' && line.outputs?.code === 'reestimate' && line.outputs.within === false
    );
  });
  const replan = (review: Review): JSX.Element => (
    <>
      <Show when={offered(props.setup, 'plan')}>
        <p class="actions">
          <button
            type="button"
            disabled={planning.state().kind === 'sending'}
            onClick={() => {
              const asked = askedOf(props.run, review);
              planAgain({
                kind: 'setup',
                ...asked,
                intent: props.intent ?? asked.intent,
                ...(props.workload === undefined ? {} : { workload: props.workload }),
                ...(props.model === undefined ? {} : { model: props.model })
              });
            }}
          >
            {words.whatFor.planAgain}
          </button>
        </p>
      </Show>
      <SentShown state={planning.state()} asked={words.whatFor.asked} />
    </>
  );
  return (
    <>
      <QuestionCard journal={props.journal} setup={props.setup} />
      <Show when={!asking()}>
        <Section id="review" heading={w.heading} intro={returned() ? undefined : w.intro}>
          <Shown outcome={props.review}>
            {(review) => (
              <>
                <Show when={returned()}>
                  {(note) => (
                    <div class="notice" role="status">
                      <p class="lead">{w.changedEstimate}</p>
                      <Show when={note().message}>{(message) => <p lang="en">{message()}</p>}</Show>
                      {replan(review)}
                    </div>
                  )}
                </Show>
                <Group heading={words.plan.heading}>
                  <ReviewShown
                    review={review}
                    grant={grant(review)}
                    pick={pick}
                    writes={fire.serves('runs_write') === true}
                    approval={
                      <Shown outcome={props.plan}>
                        {(plan) => <ApprovalShown plan={plan} writes={fire.serves('runs_write') === true} offered={offered(props.setup, 'approve')} />}
                      </Shown>
                    }
                  />
                </Group>
                <SentShown state={picking.state()} asked={w.picked} />
                <Show when={offered(props.setup, 'approve') && runId() !== undefined && props.plan?.kind === 'document' && props.plan}>
                  {(plan) => <Approval review={review} plan={plan().document} runId={runId() ?? ''} />}
                </Show>
                <Show when={!returned()}>{replan(review)}</Show>
                <SentToBrain journal={props.journal} />
              </>
            )}
          </Shown>
        </Section>
      </Show>
    </>
  );
}
