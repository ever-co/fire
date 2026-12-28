// SPDX-License-Identifier: Apache-2.0
// One candidate, drawn one way (spec F13, D-F13-22): the same component shows a candidate of a
// run's review and a candidate of the catalogue judged for this machine, ranked or kept out, so a
// candidate never looks two ways.
//
// Everything here is the estimator's, as the document carries it: the file, the memory plan, the
// speed with what it rests on, the reasons. The page works none of it out. A speed is never a
// bare number: what the figure rests on comes first, in the document's own words.

import { For, Show, type JSX } from 'solid-js';

import type {
  Candidate,
  DeviceFill,
  FilteredCandidate,
  MemoryPlan,
  PriorSource,
  RankedCandidate,
  Reason,
  SpeedBasis,
  SpeedEstimate,
  Untested,
  UntestedLicence
} from '../../shared/api/fire-v1.gen';
import { facts } from '../../shared/api/vocabulary.gen';
import { count, figure, share, size } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Prose, Size, Term, Theirs, Value, YesNo } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';

const w = words.candidate;
const wu = words.candidate.untested;

/** The name the contract gives main memory among a plan's devices. Any other is drawn by its id. */
const MAIN_MEMORY = 'ram';

/** The one kind of data a prior names that the page has a sentence for (spec F06, D-F06-93). */
const OPEN_COMMUNITY = 'open-community-data';

/** The references of a basis to open community measurements: the row's own first, then the others'. */
function community(basis: SpeedBasis): { own?: PriorSource | undefined; others: PriorSource[] } {
  const named = (basis.rests_on ?? []).filter((source) => source.kind === OPEN_COMMUNITY);
  return { own: named.find((source) => source.prior === basis.prior), others: named.filter((source) => source.prior !== basis.prior) };
}

/**
 * The page's word for a fill label, or none. Only the catalogue's own words count: an id such as
 * `constructor` names a member every object inherits, and is no word.
 */
function fillWord(label: string | null | undefined): string | undefined {
  return label !== null && label !== undefined && Object.hasOwn(w.fillLabels, label) ? w.fillLabels[label] : undefined;
}

/** How full a device is: the share, and the page's word for the label where it has one (D-F06-94). */
export function Fill(props: { fill: DeviceFill | null | undefined }): JSX.Element {
  return (
    <Show when={props.fill}>
      {(fill) => (
        <span class="fill" data-label={fill().label ?? undefined}>
          {w.full({ share: share(fill().share) })}
          <Show when={fillWord(fill().label)}>
            {(word) => <>, {word()}</>}
          </Show>
        </span>
      )}
    </Show>
  );
}

/** A candidate as either document carries it: ranked, with its place and why, or kept out, with its reasons. */
export interface CandidateDrawn {
  candidate: Candidate;
  rank?: number | undefined;
  why?: string | undefined;
  suggested?: boolean | undefined;
  memory?: MemoryPlan | null | undefined;
  speed?: SpeedEstimate | null | undefined;
  /** What the estimator notes about a ranked candidate. They are part of the answer, not errors. */
  notes?: Reason[] | undefined;
  /** Why a candidate was kept out. */
  reasons?: Reason[] | undefined;
  /** A build of a model nobody here has run: what is known of it, and its licence as the knowledge base states it (D-F13-99). */
  untested?: Untested | null | undefined;
}

/** What a review carries beside the estimator's record of a candidate. */
interface Carried {
  untested?: Untested | null | undefined;
}

/** A ranked candidate, of a review or of the judged catalogue: the two carry the same fields. */
export const rankedCandidate = (one: RankedCandidate & Carried): CandidateDrawn => ({
  candidate: one.candidate,
  rank: one.rank,
  why: one.why,
  suggested: one.suggested_for_intent,
  memory: one.memory,
  speed: one.speed,
  notes: one.notes,
  untested: one.untested
});

/** A candidate that was kept out, of a review or of the judged catalogue. */
export const filteredCandidate = (one: FilteredCandidate & Carried): CandidateDrawn => ({
  candidate: one.candidate,
  memory: one.memory,
  speed: one.speed,
  reasons: one.reasons,
  untested: one.untested
});

export function Device(props: { device: string }): JSX.Element {
  return <>{props.device === MAIN_MEMORY ? words.mainMemory : <Id>{props.device}</Id>}</>;
}

/** A list of codes with the sentence each came with. */
export function Reasons(props: { reasons: readonly { code: string; detail: string }[] }): JSX.Element {
  return (
    <ul class="reasons">
      <For each={props.reasons}>
        {(reason) => (
          <li>
            <Id>{reason.code}</Id>
            <span class="detail">
              {': '}
              <Theirs>
                <Prose text={reason.detail} />
              </Theirs>
            </span>
          </li>
        )}
      </For>
    </ul>
  );
}

/** A speed with what it rests on: the evidence and the basis first, the figure after (D-F13-7). */
export function SpeedShown(props: { speed: SpeedEstimate | null | undefined }): JSX.Element {
  return (
    <Show when={props.speed} fallback={<p class="caveat">{w.noSpeed}</p>}>
      {(speed) => (
        <div class="estimate" data-level={speed().level}>
          <p class="evidence">
            {w.evidence}: <Term name="EvidenceLevel" word={speed().level} />
          </p>
          <ul class="basis">
            <For each={speed().basis}>
              {(basis) => (
                <li data-basis={basis.basis}>
                  <span class="lead">
                    <Device device={basis.device} />: <Term name="PriorBasis" word={basis.basis} />
                  </span>{' '}
                  <Show when={community(basis).own} fallback={<>{w.measuredRows({ rows: count(basis.prior_rows) })}</>}>
                    {(own) => <>{w.openCommunity({ n: count(own().rows), count: own().rows })}</>}
                  </Show>{' '}
                  <Show when={basis.spread} fallback={w.noSpread}>
                    {(spread) => (
                      <>
                        {w.spread}: <Term name="SpreadKind" word={spread()} />
                      </>
                    )}
                  </Show>{' '}
                  <span class="quiet">
                    {w.prior} <Id>{basis.prior}</Id>
                    <Show when={basis.of}>
                      {(of) => (
                        <>
                          {'; '}
                          {w.fractionOf} <Id>{of()}</Id>
                          <Show when={facts[of()]}>
                            {(sentence) => (
                              <>
                                {' ('}
                                <Theirs>
                                  <Prose text={sentence()} />
                                </Theirs>
                                )
                              </>
                            )}
                          </Show>
                          <Show when={basis.bandwidth_gbps !== null && basis.bandwidth_gbps !== undefined}>
                            {', '}
                            {figure(basis.bandwidth_gbps ?? 0)} {w.gigabytesPerSecond}
                          </Show>
                        </>
                      )}
                    </Show>
                    {'; '}
                    {w.bytesPerToken} <Size bytes={basis.bytes_per_token} />
                    <For each={community(basis).others}>
                      {(source) => (
                        <>
                          {'; '}
                          <Id>{source.prior}</Id> {w.openCommunityOf({ n: count(source.rows), count: source.rows })}
                        </>
                      )}
                    </For>
                    <Show when={basis.overhead}>
                      {(overhead) => (
                        <>
                          {'; '}
                          {w.overhead({ ms: figure(overhead().ms) })}
                          <Show when={overhead().capped}>, {w.overheadCapped}</Show> (<Id>{overhead().prior}</Id>)
                        </>
                      )}
                    </Show>
                  </span>
                </li>
              )}
            </For>
          </ul>
          <p class="figure">
            <Show
              when={speed().tg_tps.low !== speed().tg_tps.high}
              fallback={
                <>
                  {w.about} {figure(speed().tg_tps.mid)} {w.tokensPerSecond}.{' '}
                  <span class="caveat">{w.sameEnds}</span>
                </>
              }
            >
              {figure(speed().tg_tps.low)} {w.to} {figure(speed().tg_tps.high)} {w.tokensPerSecond}, {w.middle}{' '}
              {figure(speed().tg_tps.mid)}.
            </Show>{' '}
            <span class="quiet">{w.atDepth({ tokens: count(speed().depth) })}</span>
          </p>
        </div>
      )}
    </Show>
  );
}

/** A memory plan: what is planned on each device, of what it may use, and what is to spare. */
export function MemoryShown(props: { memory: MemoryPlan | null | undefined }): JSX.Element {
  return (
    <Show when={props.memory} fallback={<p class="caveat">{w.noMemory}</p>}>
      {(memory) => (
        <>
          <p>
            <Term name="PlacementKind" word={memory().placement} />
          </p>
          <ul class="plain">
            <For each={memory().devices}>
              {(device) => (
                <li>
                  <span class="lead">
                    <Device device={device.device} />
                  </span>
                  {': '}
                  {w.planned({ planned: size(device.planned_bytes), budget: size(device.budget_bytes) })}
                  {', '}
                  {w.keptFree({ bytes: size(device.headroom_bytes) })}
                  {', '}
                  {w.toSpare({ bytes: size(device.spare_bytes) })}
                  <Show when={device.fill}>
                    {', '}
                    <Fill fill={device.fill} />
                  </Show>
                  .{' '}
                  <span class="quiet">
                    {w.weights} <Size bytes={device.weights_bytes} />, {w.contextCache} <Size bytes={device.kv_bytes} />,{' '}
                    {w.state} <Size bytes={device.state_bytes} />
                    <Show when={device.buffers_bytes !== null && device.buffers_bytes !== undefined}>
                      , {w.buffers} <Size bytes={device.buffers_bytes} />
                    </Show>
                  </span>
                </li>
              )}
            </For>
          </ul>
          <Show when={(memory().buffers ?? []).length > 0}>
            <p class="quiet">{w.buffersRest}:</p>
            <ul class="plain">
              <For each={memory().buffers}>
                {(buffer) => (
                  <li>
                    <Id>{buffer.term}</Id>, <Size bytes={buffer.bytes} />: <Term name="BufferBasis" word={buffer.basis} />
                    <Show when={buffer.note}>
                      {(note) => (
                        <span class="quiet">
                          {' '}
                          <Theirs>
                            <Prose text={note()} />
                          </Theirs>
                        </span>
                      )}
                    </Show>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </>
      )}
    </Show>
  );
}

/** The line a candidate is known by before it is opened. It carries no speed: a speed needs its basis. */
function Headline(props: { one: CandidateDrawn }): JSX.Element {
  const candidate = (): Candidate => props.one.candidate;
  return (
    <>
      {/* The first words of a tier candidate's line, in the weight of the model's name: never a badge (D-F13-99). */}
      <Show when={props.one.untested}>
        <span class="title">{wu.notYetTested}</span>
        {' · '}
      </Show>
      <Show when={props.one.rank !== undefined}>
        <span class="rank">{w.rank({ n: count(props.one.rank ?? 0) })}</span>{' '}
      </Show>
      <span class="title">
        <Id>{candidate().model}</Id>
      </span>
      <Show when={candidate().quant}>{(quant) => <> · <Value>{quant()}</Value></>}</Show>
      <Show when={candidate().weights_bytes !== null && candidate().weights_bytes !== undefined}>
        {' · '}
        {size(candidate().weights_bytes ?? 0)}
      </Show>
      <Show when={props.one.memory?.context}>
        {(tokens) => (
          <>
            {' · '}
            {w.contextShort({ tokens: count(tokens()) })}
          </>
        )}
      </Show>
      <Show when={props.one.reasons !== undefined && props.one.reasons.length > 0}>
        {' · '}
        <span class="codes" translate="no">
          {(props.one.reasons ?? []).map((reason) => reason.code).join(', ')}
        </span>
      </Show>
    </>
  );
}

/** The context a plan serves and the model's own, where the plan states both. */
function servedContext(memory: CandidateDrawn['memory']): { served: number; native: number } | undefined {
  const served = memory?.context;
  const native = memory?.context_native;
  return served === null || served === undefined || native === null || native === undefined ? undefined : { served, native };
}

/** The repository's page, drawn as a link only where it is a secure web address. */
function webPage(page: string | null | undefined): string | undefined {
  if (page === null || page === undefined) return undefined;
  try {
    return new URL(page).protocol === 'https:' ? page : undefined;
  } catch {
    return undefined;
  }
}

/** The step a licence's class asks, in the page's words; a step the page has no word for, by its word. */
function StepShown(props: { step: string }): JSX.Element {
  return <Show when={wu.steps[props.step]} fallback={<Id>{props.step}</Id>}>{(said) => <>{said()}</>}</Show>;
}

/**
 * A build of a model nobody here has run, in the order D-F13-99 gives: that it is not yet tested;
 * what is known of it and what is not; its licence as the knowledge base states it, with the step
 * its class asks. What the memory and the speed rest on are the plan's notes, drawn below them.
 * The page writes no sentence about a licence: each is the document's, word for word.
 */
export function UntestedShown(props: { untested: Untested }): JSX.Element {
  const untested = (): Untested => props.untested;
  const licence = (): UntestedLicence => props.untested.licence;
  return (
    <div class="notice" data-kind="untested">
      <p class="lead">{wu.notYetTested}</p>
      <p>{wu.nobodyRan}</p>
      <p class="lead">{wu.known}</p>
      <Facts>
        <Fact label={wu.repository}>
          <Id>{untested().repo}</Id>
        </Fact>
        <Fact label={wu.commit}>
          <Id>{untested().revision}</Id>
        </Fact>
        <Fact label={wu.file}>
          <Id>{untested().file}</Id>
        </Fact>
        <Fact label={wu.size}>
          <Size bytes={untested().bytes} />
        </Fact>
        <Fact label={wu.digest}>
          <Id>{untested().sha256}</Id>
        </Fact>
        <Fact label={wu.read}>
          <Value>{untested().read}</Value>
        </Fact>
        <Show when={untested().base}>
          {(base) => (
            <Fact label={wu.madeFrom}>
              <Id>{base()}</Id>
            </Fact>
          )}
        </Show>
        <Show when={untested().like}>
          {(like) => (
            <Fact label={wu.plannedLike}>
              <Id>{like()}</Id>
            </Fact>
          )}
        </Show>
        <Show when={untested().architecture}>
          {(architecture) => (
            <Fact label={wu.architecture}>
              <Id>{architecture()}</Id>
            </Fact>
          )}
        </Show>
        <Show when={untested().gated !== false}>
          <Fact label={wu.gated}>{untested().gated === 'manual' ? wu.gatedManual : wu.gatedAuto}</Fact>
        </Show>
      </Facts>
      <p class="lead">{wu.notKnown}</p>
      <p>{wu.notKnownList}</p>
      <p class="lead">{wu.licence}</p>
      <Show when={licence().claim}>
        {(claim) => (
          <p>
            <Theirs>
              <Prose text={claim()} />
            </Theirs>
          </p>
        )}
      </Show>
      <Facts>
        <Fact label={wu.tagged}>
          <Id>{licence().tag}</Id>
          <Show when={licence().name}>
            {(name) => (
              <>
                {' ('}
                <Id>{name()}</Id>)
              </>
            )}
          </Show>
        </Fact>
        <Show when={licence().model_licence}>
          {(model) => (
            <Fact label={wu.modelLicence}>
              <Id>{model()}</Id>
            </Fact>
          )}
        </Show>
        <Fact label={wu.terms}>
          <Id>{licence().spdx}</Id>
          <Show when={licence().by}>
            {(by) => (
              <>
                {', '}
                {wu.termsBy} <Term name="LicenceBy" word={by()} />
              </>
            )}
          </Show>
        </Fact>
        <Fact label={wu.commercial}>
          <Term name="Commercial" word={licence().commercial} />
        </Fact>
        <Fact label={wu.class}>
          <Term name="LicenceClass" word={licence().class} />
        </Fact>
        <Show when={licence().class !== 'permissive'}>
          <Fact label={wu.restricts}>
            <Term name="Restriction" word={licence().restricted} />
            <Show when={licence().says}>
              {(says) => (
                <p>
                  <Theirs>
                    <Prose text={says()} />
                  </Theirs>
                </p>
              )}
            </Show>
          </Fact>
        </Show>
        <Fact label={wu.step}>
          <Show when={licence().step} fallback={wu.noStep}>
            {(step) => (
              <>
                <StepShown step={step()} />
                <Show when={licence().describe}>
                  {(describe) => (
                    <>
                      {' '}
                      <Theirs>
                        <Prose text={describe()} />
                      </Theirs>
                    </>
                  )}
                </Show>
              </>
            )}
          </Show>
        </Fact>
        <Show when={webPage(licence().page)}>
          {(page) => (
            <Fact label={wu.licenceText}>
              <a href={page()} target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer">
                {wu.repositoryPage}
              </a>
            </Fact>
          )}
        </Show>
      </Facts>
    </div>
  );
}

/** Everything the document says about one candidate. */
export function CandidateFacts(props: { one: CandidateDrawn }): JSX.Element {
  const candidate = (): Candidate => props.one.candidate;
  return (
    <>
      <Show when={props.one.untested}>{(untested) => <UntestedShown untested={untested()} />}</Show>
      <Show when={props.one.reasons !== undefined && props.one.reasons.length > 0}>
        <div class="notice" data-kind="kept-out">
          <p class="lead">{w.keptOut}</p>
          <Reasons reasons={props.one.reasons ?? []} />
        </div>
      </Show>
      <Facts>
        <Fact label={w.model}>
          <Id>{candidate().model}</Id>
        </Fact>
        <Fact label={w.file}>
          <Id>{candidate().artifact}</Id>
        </Fact>
        <Fact label={w.quantisation}>
          <Maybe value={candidate().quant} />
          <Show when={candidate().bpw}>
            {(bpw) => (
              <>
                {', '}
                {figure(bpw())} {w.bitsPerWeight}
              </>
            )}
          </Show>
        </Fact>
        <Fact label={w.fileSize}>
          <Size bytes={candidate().weights_bytes} />
        </Fact>
        <Fact label={w.engine}>
          <Id>{candidate().engine}</Id>
          <Show when={candidate().backend}>
            {(backend) => (
              <>
                {', '}
                {w.backend} <Term name="Backend" word={backend()} />
              </>
            )}
          </Show>
        </Fact>
        <Fact label={w.context}>
          {/* A model served without a context states none (spec F06, D-F06-76). */}
          <Maybe value={servedContext(props.one.memory)}>
            {(context) => <>{w.contextOf({ served: count(context.served), native: count(context.native) })}</>}
          </Maybe>
        </Fact>
        <Fact label={w.memory}>
          <MemoryShown memory={props.one.memory} />
        </Fact>
        <Fact label={w.speed}>
          <SpeedShown speed={props.one.speed} />
        </Fact>
        <Show when={props.one.why}>
          {(why) => (
            <Fact label={w.why}>
              <Theirs>
                <Prose text={why()} />
              </Theirs>
            </Fact>
          )}
        </Show>
        <Show when={props.one.suggested !== undefined}>
          <Fact label={w.suggested}>
            <YesNo value={props.one.suggested} />
          </Fact>
        </Show>
        <Fact label={w.trust}>
          <Term name="ArtifactTrust" word={candidate().trust} />
        </Fact>
      </Facts>
      <Show when={props.one.notes !== undefined && props.one.notes.length > 0}>
        <p class="lead">{w.notes}</p>
        <p class="quiet">{w.notesIntro}</p>
        <Reasons reasons={props.one.notes ?? []} />
      </Show>
    </>
  );
}

/** A candidate in a list: one line, which opens to everything the document says about it. */
export function CandidateShown(props: { one: CandidateDrawn; open?: boolean; act?: ((one: CandidateDrawn) => JSX.Element) | undefined }): JSX.Element {
  return (
    <li class="candidate" data-kept-out={props.one.reasons !== undefined && props.one.reasons.length > 0}>
      <details open={props.open === true}>
        <summary>
          <Headline one={props.one} />
        </summary>
        <CandidateFacts one={props.one} />
      </details>
      {props.act?.(props.one)}
    </li>
  );
}

/** A list of candidates, in the order the document gives them. */
export function Candidates(props: { list: CandidateDrawn[]; ordered?: boolean; act?: ((one: CandidateDrawn) => JSX.Element) | undefined }): JSX.Element {
  const items = (): JSX.Element => <For each={props.list}>{(one) => <CandidateShown one={one} act={props.act} />}</For>;
  return props.ordered === true ? <ol class="candidates">{items()}</ol> : <ul class="candidates">{items()}</ul>;
}
