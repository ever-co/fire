// SPDX-License-Identifier: Apache-2.0
// A run's review, as `fire plan` prints it (spec F13, D-F13-23).
//
// The server sends the stored review, which is the document the command printed. This draws it:
// the choice with its file, its memory and its speed with what that rests on; the other
// candidates in rank order; the candidates kept out, each with its reasons; the downloads; the
// steps; the actions they resolve to, with a variant's own way back apart; what a failed step may
// switch to (D-F13-29); the notes. An intent that nothing meets is an answer and is
// drawn as one: the reasons
// with their counts, and the nearest intent that would rank something, as the review gives them.
// Nothing here is worked out by the page.

import { For, Match, Show, Switch, type JSX } from 'solid-js';

import type { ActionPreview, Alternate, Card, Download, GrantOffer, Intent, Review, SlotReview, Unverified } from '../../shared/api/fire-v1.gen';
import { count } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Prose, Size, Term, Theirs, Value, YesNo } from '../../shared/ui/pieces';
import { common, words } from '../../i18n/locale';
import { type CandidateDrawn, CandidateFacts, Candidates, filteredCandidate, rankedCandidate, Reasons } from './Candidate';
import { StepShown, TotalsShown } from './Plan';
import { Group, Heading } from './Section';

const w = words.review;

/** The note with which a review says that the time and the restarts were not estimated. */
const TIME_NOT_ESTIMATED = 'time_not_estimated';

/** The phase of a variant's own way back, which an undo carries out and a run never does. */
const ROLLBACK = 'rollback';

/** One action of the plan: what a setup would carry out, as the review states it (spec F13, AR-F13-1). */
function ActionShown(props: { action: ActionPreview }): JSX.Element {
  const step = (): string => {
    const id = props.action.step.id;
    return id === undefined || id === null || id === '' ? props.action.step.recipe : `${props.action.step.recipe}#${id}`;
  };
  return (
    <li value={props.action.n}>
      <Heading under={2}>
        {w.action} {count(props.action.n)}
      </Heading>
      <Show when={props.action.undo === 'irreversible'}>
        <p class="lead irreversible">{words.reviewCard.cannotBeUndone}</p>
      </Show>
      <Facts>
        <Fact label={w.actionKind}>
          <Term name="StepKind" word={props.action.kind} />
        </Fact>
        <Fact label={w.actionStep}>
          <Id>{step()}</Id>
        </Fact>
        <Fact label={words.plan.safety}>
          <Term name="SafetyClass" word={props.action.safety} />
        </Fact>
        <Fact label={words.plan.undo}>
          <Term name="UndoKind" word={props.action.undo} />
        </Fact>
        <Fact label={words.plan.consent}>
          {props.action.consent.length === 0 ? words.plan.noConsent : <Value>{props.action.consent.join(', ')}</Value>}
        </Fact>
        <Show when={props.action.downloads.length > 0}>
          <Fact label={words.plan.downloads}>
            <ul class="plain">
              <For each={props.action.downloads}>
                {(download) => (
                  <li>
                    <Id>{download.artifact}</Id>, <Size bytes={download.bytes} />
                  </li>
                )}
              </For>
            </ul>
          </Fact>
        </Show>
        <Show when={props.action.writes.length > 0}>
          <Fact label={w.actionWrites}>
            <ul class="plain">
              <For each={props.action.writes}>
                {(path) => (
                  <li>
                    <Id>{path}</Id>
                  </li>
                )}
              </For>
            </ul>
          </Fact>
        </Show>
        <Show when={props.action.launches}>
          {(program) => (
            <Fact label={w.actionStarts}>
              <Id>{program().bin}</Id>, {count(program().args.length)} {w.actionArguments}
            </Fact>
          )}
        </Show>
        <Show when={props.action.service}>
          {(service) => (
            <Fact label={w.actionService}>
              <Id>{service()}</Id>
            </Fact>
          )}
        </Show>
      </Facts>
    </li>
  );
}

/** A question that was put and that nobody answered. */
function CardShown(props: { card: Card }): JSX.Element {
  return (
    <li>
      <Switch>
        <Match when={props.card.kind === 'prepared' && props.card}>
          {(card) => (
            <>
              <Theirs>
                <Prose text={card().text} />
              </Theirs>{' '}
              <span class="quiet" lang="en">
                ({card().options.map((option) => option.label).join(', ')})
              </span>
            </>
          )}
        </Match>
        <Match when={props.card.kind === 'free' && props.card}>
          {(card) => (
            <>
              <Theirs>
                <Prose text={card().text} />
              </Theirs>{' '}
              <span class="quiet" lang="en">
                ({card().options.join(', ')})
              </span>
            </>
          )}
        </Match>
        <Match when={props.card.kind === 'pick' && props.card}>
          {(card) => (
            <>
              {w.pickCard({ slot: card().slot })}: {card().candidates.map((candidate) => candidate.id).join(', ')}
            </>
          )}
        </Match>
      </Switch>
    </li>
  );
}

/** A slot nothing was chosen for: the reasons with their counts, and the way out, as the review gives them. */
function UndecidedShown(props: { slot: SlotReview; onIntent: ((intent: Intent) => void) | undefined }): JSX.Element {
  return (
    <Show when={props.slot.undecided}>
      {(undecided) => (
        <div class="notice" data-kind="undecided">
          <p class="lead">{w.undecided({ slot: props.slot.slot })}</p>
          <p>
            {w.cause}: <Id>{undecided().cause}</Id>
            <Show when={undecided().reason}>
              {(reason) => (
                <>
                  {'. '}
                  <Theirs>
                    <Prose text={reason().text} />
                  </Theirs>
                </>
              )}
            </Show>
          </p>
          <p>{w.judged({ n: count(undecided().candidates) })}</p>
          <ul>
            <For each={undecided().kept_out_for}>
              {(group) => (
                <li>
                  <span class="lead">
                    {w.keptOutFor({ n: count(group.candidates), of: count(undecided().candidates) })} <Id>{group.code}</Id>
                  </span>
                  <span class="detail">
                    {'. '}
                    {w.forExample}{' '}
                    <Theirs>
                      <Prose text={group.example} />
                    </Theirs>
                  </span>
                </li>
              )}
            </For>
          </ul>
          <Show when={undecided().nearest_intent} fallback={<p>{w.noNearest}</p>}>
            {(nearest) => (
              <>
                <p>
                  {w.nearest}: <Term name="Intent" word={nearest()} />
                </p>
                <p>
                  <Prose text={w.planFor({ intent: nearest() })} />
                </p>
                <Show when={props.onIntent}>
                  {(onIntent) => (
                    <p>
                      <button type="button" onClick={() => onIntent()(nearest())}>
                        {w.rankFor({ intent: nearest() })}
                      </button>
                    </p>
                  )}
                </Show>
              </>
            )}
          </Show>
        </div>
      )}
    </Show>
  );
}

function SlotShown(props: {
  slot: SlotReview;
  onIntent: ((intent: Intent) => void) | undefined;
  pick?: ((slot: string, one: CandidateDrawn) => JSX.Element) | undefined;
}): JSX.Element {
  const slot = (): SlotReview => props.slot;
  return (
    <li class="slot">
      <Heading under={2}>
        <Value>{slot().slot}</Value>
      </Heading>
      <UndecidedShown slot={slot()} onIntent={props.onIntent} />
      <Show when={slot().chosen}>
        {(chosen) => (
          <>
            <Facts>
              <Fact label={w.chosenBy}>
                <Term name="ChosenBy" word={slot().chosen_by} />
              </Fact>
              <Fact label={w.why}>
                <Maybe value={slot().why}>
                  {(why) => (
                    <Theirs>
                      <Prose text={why} />
                    </Theirs>
                  )}
                </Maybe>
              </Fact>
              <Show when={slot().rung}>
                <Fact label={w.rung}>
                  <Term name="Rung" word={slot().rung} />
                </Fact>
              </Show>
              <Show when={slot().abstained}>
                {(abstained) => (
                  <Fact label={w.abstained}>
                    <Theirs>{abstained().text}</Theirs>
                  </Fact>
                )}
              </Show>
              <Show when={slot().tied}>
                {(tied) => <Fact label={w.tied}>{tied().map((id) => id ?? common.none).join(', ')}</Fact>}
              </Show>
            </Facts>
            <CandidateFacts one={rankedCandidate(chosen())} />
          </>
        )}
      </Show>
      <Show when={slot().problems.length > 0}>
        <p class="lead">{w.problems}</p>
        <Reasons reasons={slot().problems} />
      </Show>
      <Show when={slot().refused.length > 0}>
        <p class="lead">{w.refused}</p>
        <ul>
          <For each={slot().refused}>
            {(refused) => (
              <li>
                <Id>{refused.candidate}</Id>: <Id>{refused.violation}</Id>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <Show when={slot().unanswered.length > 0}>
        <p class="lead">{w.unanswered}</p>
        <ul>
          <For each={slot().unanswered}>{(card) => <CardShown card={card} />}</For>
        </ul>
      </Show>
      <Show when={slot().others.length > 0}>
        <details>
          <summary>{w.others({ n: count(slot().others.length) })}</summary>
          <Candidates list={slot().others.map(rankedCandidate)} ordered act={props.pick === undefined ? undefined : (one) => props.pick?.(slot().slot, one)} />
        </details>
      </Show>
      <Show when={slot().kept_out.length > 0}>
        <details>
          <summary>{w.keptOut({ n: count(slot().kept_out.length) })}</summary>
          <Candidates list={slot().kept_out.map(filteredCandidate)} />
        </details>
      </Show>
    </li>
  );
}

function DownloadShown(props: { download: Download }): JSX.Element {
  const download = (): Download => props.download;
  return (
    <li>
      <Heading under={2}>
        <Id>{download().artifact}</Id>
      </Heading>
      <Facts>
        <Fact label={w.downloadSize}>
          <Size bytes={download().bytes} />
        </Fact>
        <Fact label={w.licence}>
          <Maybe value={download().licence} />
        </Fact>
        <Fact label={w.hosts}>{download().hosts.length === 0 ? common.none : <Value>{download().hosts.join(', ')}</Value>}</Fact>
        <Fact label={w.consent}>
          <Show when={download().disk?.large_download === true} fallback={<YesNo value={download().disk?.large_download} />}>
            {w.largeDownload}
          </Show>
        </Fact>
        <Fact label={w.acceptance}>
          <YesNo value={download().requires_acceptance} />
        </Fact>
        <Fact label={w.gated}>
          <YesNo value={download().gated} />
        </Fact>
        <Fact label={w.downloadFor}>
          <Term name="DownloadFor" word={download().what} />
        </Fact>
        <Show when={download().disk}>
          {(disk) => (
            <>
              <Fact label={w.target}>
                <Maybe value={disk().target}>{(target) => <Id>{target}</Id>}</Maybe>
              </Fact>
              <Fact label={w.fits}>
                <YesNo value={disk().fits} />
              </Fact>
              <Show when={disk().problems.length > 0}>
                <Fact label={w.diskProblems}>
                  <Reasons reasons={disk().problems} />
                </Fact>
              </Show>
            </>
          )}
        </Show>
      </Facts>
    </li>
  );
}

export function ReviewShown(props: {
  review: Review;
  onIntent?: ((intent: Intent) => void) | undefined;
  /** What a person may do with a wider grant a step offers: plan again at it (D-F13-39). */
  grant?: ((offer: GrantOffer) => JSX.Element) | undefined;
  /** What a person may do with another candidate of a slot: pick it (D-F13-38). */
  pick?: ((slot: string, one: CandidateDrawn) => JSX.Element) | undefined;
  /**
   * Whether the server carries runs (`runs_write`): the review then says what the plan fetches and
   * does once approved, not M2's read-only sentences (D-F13-81).
   */
  writes?: boolean | undefined;
  /** Where the plan's approval stands, as the plan states it; M2's sentence without it. */
  approval?: JSX.Element | undefined;
}): JSX.Element {
  const review = (): Review => props.review;
  const timeNote = (): string | undefined => review().notes.find((note) => note.code === TIME_NOT_ESTIMATED)?.detail;
  // A variant's own way back is in the list and in its digest, and only an undo carries it out
  // (spec F13, D-F13-29): it is drawn apart, never among what a setup would carry out.
  const undoes = (action: ActionPreview): boolean => action.step.phase === ROLLBACK;
  const carried = (): ActionPreview[] => (review().actions ?? []).filter((action) => !undoes(action));
  const undoing = (): ActionPreview[] => (review().actions ?? []).filter(undoes);
  const alternates = (): Alternate[] => review().plan.alternates ?? [];
  // The steps a policy left to a person, as its refusal names them (D-F13-104).
  const left = (n: number): Unverified | undefined => (review().policy_refusal?.unverified ?? []).find((one) => one.n === n);
  return (
    <div class="review" data-outcome={review().outcome}>
      <Facts>
        <Fact label={w.outcome}>
          <Term name="ReviewOutcome" word={review().outcome} />
        </Fact>
        <Fact label={w.intent}>
          <Term name="Intent" word={review().intent} />
        </Fact>
        <Fact label={w.hardwareClass}>
          <Maybe value={review().hardware_class}>{(name) => <Id>{name}</Id>}</Maybe>
        </Fact>
        <Fact label={w.release}>{count(review().kb_release)}</Fact>
        <Fact label={w.brain}>
          <Term name="BrainKind" word={review().brain.kind} />
          <span class="quiet">
            {' '}
            {w.brainCalls({ n: count(review().brain.calls) })}{' '}
            {review().brain.leaves_machine ? w.leavesMachine : w.staysOnMachine}
          </span>
          <Show when={review().brain.replaced}>{(replaced) => <p lang="en">{replaced()}</p>}</Show>
        </Fact>
        <Fact label={w.approval}>
          {props.approval ?? (props.writes === true ? words.plan.notApprovedYet : words.plan.notApproved)}
          {/* What the policy in force said when it did not approve the plan by itself, in its words (D-F13-104). */}
          <Show when={review().policy_refusal}>
            {(refusal) => (
              <div class="notice" data-kind="policy-refused">
                <p class="lead">{words.reviewCard.policyRefused}</p>
                <p lang="en">
                  <Prose text={refusal().detail} />
                </p>
                <p class="codes">
                  <Id>{refusal().code}</Id>
                </p>
              </div>
            )}
          </Show>
        </Fact>
      </Facts>

      <Show when={(review().explanation ?? []).length > 0}>
        <div class="notice" data-kind="explanation">
          <For each={review().explanation}>
            {(sentence) => (
              <p lang="en">
                <Prose text={sentence} />
              </p>
            )}
          </For>
        </div>
      </Show>

      <Show when={review().refused_pick}>
        {(pick) => (
          <div class="notice" data-kind="refused-pick">
            <p class="lead">
              {w.refusedPick} <Id>{pick().model}</Id>
            </p>
            <p lang="en">
              <Prose text={pick().detail} />
            </p>
            <p class="codes">
              <Id>{pick().violation}</Id>
            </p>
            <Candidates
              list={[
                ...[pick().ranked].flatMap((one) => (one === null || one === undefined ? [] : [rankedCandidate(one)])),
                ...pick().kept_out.map(filteredCandidate)
              ]}
            />
          </div>
        )}
      </Show>

      <Group heading={w.slots} level={4}>
        <ul class="cards">
          <For each={review().slots}>{(slot) => <SlotShown slot={slot} onIntent={props.onIntent} pick={props.pick} />}</For>
        </ul>
      </Group>

      <Group heading={w.downloads} level={4}>
        <p class="quiet">{props.writes === true ? w.downloadsIntroCarried : w.downloadsIntro}</p>
        <Show when={review().downloads.length > 0} fallback={<p>{w.noDownloads}</p>}>
          <ul class="cards">
            <For each={review().downloads}>{(download) => <DownloadShown download={download} />}</For>
          </ul>
        </Show>
      </Group>

      <Group heading={words.plan.steps} level={4}>
        <Show when={review().steps.length > 0} fallback={<p>{w.noSteps}</p>}>
          <ol class="cards">
            <For each={review().steps}>{(step) => <StepShown step={step} grant={props.grant} left={left(step.n)} />}</For>
          </ol>
        </Show>
      </Group>

      <Group heading={w.actions} level={4}>
        <p class="quiet">{props.writes === true ? w.actionsIntroCarried : w.actionsIntro}</p>
        <Show when={carried().length > 0} fallback={<p>{w.noActions}</p>}>
          <ol class="cards">
            <For each={carried()}>{(action) => <ActionShown action={action} />}</For>
          </ol>
          <Show when={review().plan.actions_sha256}>
            {(digest) => (
              <p>
                {w.actionsDigest} <Id>{digest()}</Id>
              </p>
            )}
          </Show>
        </Show>
      </Group>

      <Show when={undoing().length > 0}>
        <Group heading={w.undoing} level={4}>
          <p class="quiet">
            <Prose text={w.undoingIntro} />
          </p>
          <ol class="cards">
            <For each={undoing()}>{(action) => <ActionShown action={action} />}</For>
          </ol>
        </Group>
      </Show>

      <Show when={alternates().length > 0}>
        <Group heading={w.alternates} level={4}>
          <p class="quiet">{w.alternatesIntro}</p>
          <ul class="cards">
            <For each={alternates()}>
              {(alternate) => (
                <li>
                  <Heading under={2}>
                    {w.alternateFails} <Id>{`${alternate.recipe}#${alternate.step}`}</Id>, {w.alternateVariant}{' '}
                    <Id>{alternate.variant}</Id> ({w.alternateAlt} <Id>{alternate.alt}</Id>)
                  </Heading>
                  <ol class="cards">
                    <For each={alternate.actions}>{(action) => <ActionShown action={action} />}</For>
                  </ol>
                  <p>
                    {w.alternateDigest} <Id>{alternate.actions_sha256}</Id>
                  </p>
                </li>
              )}
            </For>
          </ul>
          <Show when={review().plan.alternates_sha256}>
            {(digest) => (
              <p>
                {w.alternatesDigest} <Id>{digest()}</Id>
              </p>
            )}
          </Show>
        </Group>
      </Show>

      <Show when={review().notes.length > 0}>
        <Group heading={w.notes} level={4}>
          <p class="quiet">{w.notesIntro}</p>
          <Reasons reasons={review().notes} />
        </Group>
      </Show>

      <Group heading={words.plan.totals} level={4}>
        <TotalsShown totals={review().totals} timeNotEstimated={timeNote()} />
      </Group>
    </div>
  );
}
