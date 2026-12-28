// SPDX-License-Identifier: Apache-2.0
// The setup view (spec F13, §9): the steps of the setup as a timeline, and the open step's cards as
// the canvas.
//
// Which step is open is worked out by one table over the server's own words (`steps.ts`); the
// person may open any step to read it, and the server's next word opens its step again. The page
// reads `status` first and everything else once it has answered (D-F13-32), reads `status` again on
// every `setup` and `operation` event, reads the setup run's documents again when that run's events
// say something new, and reads everything again after every command it sent, at an operation's end,
// and when the setup run is put down (D-F13-93). Nothing is polled, and the page decides nothing:
// every button sends a person's choice, and which buttons exist is `offers`.

import { batch, createEffect, createMemo, createResource, createSignal, on, onCleanup, Show, untrack, type JSX } from 'solid-js';

import { words } from '../i18n/locale';
import { get, post, type DocumentRoute, type Fetch, type Outcome, type RouteParameters, type RouteQuery } from '../shared/api/client';
import { asRunEvent, NOT_OF_A_SETUP } from '../shared/api/events';
import type { Intent, Operation, Review, Routes, Status, WritingRoute } from '../shared/api/fire-v1.gen';
import { openStream, type StreamEvent, type StreamState } from '../shared/api/stream';
import { moment } from '../shared/format';
import { Id, Prose, Shown, Term } from '../shared/ui/pieces';
import { BrainCard } from './cards/Brain';
import { KnowledgeCard } from './cards/Knowledge';
import { MachineCard } from './cards/Machine';
import { WelcomeCard } from './cards/Welcome';
import { WhatForCard, type Choices } from './cards/WhatFor';
import { command, FireProvider, type Fire } from './fire';
import { MeasuredCard } from './cards/Measured';
import { PlanAgainCard } from './cards/PlanAgain';
import { ReadyCard } from './cards/Ready';
import { ReviewCard } from './cards/Review';
import { SettingUpCard } from './cards/SettingUp';
import { SharingState } from './cards/Sharing';
import { UndoCard } from './cards/Undo';
import { CatalogueSection } from './sections/Catalogue';
import { Inside } from './sections/Section';
import { StatusSection } from './sections/Status';
import { StreamSection } from './sections/Stream';
import { offered, openStep, situation, STEPS, type Step } from './steps';
import { Timeline, type Holds } from './Timeline';

/** How many events the page keeps on show. Older ones leave the page, not the server. */
const EVENTS_KEPT = 50;

/** The commands after which focus stays where the person is: a pick rewrites the review, a key is made on Ready. */
const STAYS: readonly WritingRoute[] = ['/fire/v1/runs/{run_id}/picks', '/fire/v1/keys'];

/**
 * The states in which Fire no longer carries a run (F09's run states): it waits for a person, for a
 * restart or for its brain, or it ended. What the run changed on the machine is on disk then, so the
 * setup run's entering one reads everything again (D-F13-93).
 */
const PUT_DOWN: readonly string[] = ['REVIEW', 'WAITING_APPROVAL', 'WAITING_REBOOT', 'PAUSED_BRAIN', 'DONE', 'FAILED', 'CANCELLED'];

export function SetupView(props: { fetch?: Fetch }): JSX.Element {
  const options = (): { fetch?: Fetch } => (props.fetch === undefined ? {} : { fetch: props.fetch });
  // Counts the readings of everything; "read again" and the end of an operation read everything.
  const [reading, setReading] = createSignal(1);
  // Counts the readings of `status` alone, which every `setup` and `operation` event asks for.
  const [statusReading, setStatusReading] = createSignal(1);
  // Counts the readings of the setup run's documents, which its events ask for.
  const [runReading, setRunReading] = createSignal(1);
  const [readAt, setReadAt] = createSignal(new Date().toISOString());
  const readAgain = (): void => {
    setReading((n) => n + 1);
    setReadAt(new Date().toISOString());
  };

  const read = <R extends DocumentRoute>(route: R, parameters?: RouteParameters, query?: RouteQuery): Promise<Outcome<Routes[R]>> =>
    get(route, parameters, { ...options(), ...(query === undefined ? {} : { query }) });

  const [status] = createResource(
    () => ({ all: reading(), status: statusReading() }),
    () => read('/fire/v1/status')
  );
  const statusDocument = (): Status | undefined => {
    const outcome = status();
    return outcome?.kind === 'document' ? outcome.document : undefined;
  };
  // A feature is asked for by name, never guessed from a version. `undefined` while status is read.
  const serves = (feature: string): boolean | undefined => {
    const outcome = status();
    return outcome?.kind === 'document' ? outcome.document.api_features.includes(feature) : undefined;
  };
  // Everything else is read once status has answered, so a page whose session Fire does not take
  // makes the one request that failed and no other (D-F13-32).
  const afterStatus = (): number | false => (status() === undefined ? false : reading());
  const when = (feature: string): number | false => (serves(feature) === true ? reading() : false);

  const [kb] = createResource(afterStatus, () => read('/fire/v1/kb'));
  const [brains] = createResource(afterStatus, () => read('/fire/v1/brain'));
  const [machine] = createResource(afterStatus, () => read('/fire/v1/machine'));
  const [catalogue] = createResource(afterStatus, () => read('/fire/v1/catalog'));
  const [hardwareClass] = createResource(() => when('machine_class'), () => read('/fire/v1/machine/class'));
  const [workloads] = createResource(() => when('workloads'), () => read('/fire/v1/workloads'));
  const [services] = createResource(() => when('services'), () => read('/fire/v1/services'));
  const [active] = createResource(() => when('active'), () => read('/fire/v1/active'));
  // Sharing benchmark results (spec F18, D-F18-10; F13 D-F13-97): the switch's state, where it is served.
  const [sharing] = createResource(() => when('sharing'), () => read('/fire/v1/sharing'));

  // The setup run is the one `Status.setup` names (F12 D-F12-65); the page picks none of its own.
  const setupRun = createMemo((): string | undefined => statusDocument()?.setup?.run_id ?? undefined);
  const runKey = (): false | { runId: string; all: number; run: number } => {
    const runId = setupRun();
    return runId === undefined ? false : { runId, all: reading(), run: runReading() };
  };
  const [run] = createResource(runKey, ({ runId }) => read('/fire/v1/runs/{run_id}', { run_id: runId }));
  const [plan] = createResource(runKey, ({ runId }) => read('/fire/v1/runs/{run_id}/plan', { run_id: runId }));
  const [review] = createResource(runKey, ({ runId }) => read('/fire/v1/runs/{run_id}/review', { run_id: runId }));
  const [journal] = createResource(runKey, ({ runId }) => read('/fire/v1/runs/{run_id}/journal', { run_id: runId }));
  const [tuning] = createResource(
    () => (serves('run_tuning') === true ? runKey() : false),
    ({ runId }) => read('/fire/v1/runs/{run_id}/tuning', { run_id: runId })
  );
  const [bench] = createResource(
    () => (serves('run_bench') === true ? runKey() : false),
    ({ runId }) => read('/fire/v1/runs/{run_id}/bench', { run_id: runId })
  );
  const runDocument = () => {
    const outcome = run();
    return outcome?.kind === 'document' && outcome.document.run_id === setupRun() ? outcome.document : undefined;
  };

  // Where the setup stands, from the server's words alone.
  const now = createMemo(() => {
    const kbOutcome = kb();
    const brainsOutcome = brains();
    const classOutcome = hardwareClass();
    return situation({
      status: statusDocument() ?? { state: 'new' },
      kb:
        kbOutcome === undefined || kbOutcome.kind === 'document'
          ? { kind: 'document' }
          : kbOutcome.kind === 'refused'
            ? { kind: 'refused', code: kbOutcome.refusal.code }
            : { kind: kbOutcome.kind },
      brains: brainsOutcome?.kind === 'document' ? brainsOutcome.document : undefined,
      profile: classOutcome?.kind === 'document' ? classOutcome.document.profile : undefined,
      run: runDocument()
    });
  });
  // Fire ranks a measured machine: where the class was worked out from a look just taken, step 5
  // asks for the measurement first (D-F13-83). A server that serves no class is not asked about it.
  const measured = (): boolean => {
    if (serves('machine_class') !== true) return true;
    const outcome = hardwareClass();
    return outcome !== undefined && !(outcome.kind === 'document' && 'probed' in outcome.document.profile);
  };
  const open = createMemo(() => openStep(now()).step);
  // The step the person opened to read, until the server's words open another.
  const [picked, setPicked] = createSignal<Step>();
  // A command the person sent that moves the setup: the next step it opens takes focus (D-F13-90).
  const [following, setFollowing] = createSignal(false);
  const toHeading = (): void => queueMicrotask(() => document.getElementById('step-heading')?.focus());
  createEffect(
    on(
      open,
      () => {
        setPicked(undefined);
        if (untrack(following)) {
          setFollowing(false);
          toHeading();
        }
      },
      { defer: true }
    )
  );
  const shown = (): Step => picked() ?? open();
  const show = (step: Step): void => {
    setPicked(step === open() ? undefined : step);
    setFollowing(false);
    // Moving to another step is a person's act: focus goes to that step's heading (D-F13-49).
    toHeading();
  };

  // What the person chose on steps 4 and 5. Kept while the page is open; sent only with "Plan".
  const [device, setDevice] = createSignal<string>();
  const [choices, setChoices] = createSignal<Choices>({ intent: undefined, workload: undefined, model: undefined });

  const fire: Fire = {
    read,
    async send(route, parameters, body, sendOptions = {}) {
      // A pick and a key keep the person where they are; any other command moves the setup on.
      if (!STAYS.includes(route)) setFollowing(true);
      const outcome = await post(route, parameters, body, { ...options(), ...sendOptions });
      // Whatever the answer, what it changed is read: nothing is assumed (D-F13-33).
      readAgain();
      return outcome;
    },
    serves,
    reading
  };

  // "Start" (D-F13-35): the knowledge base first, then the machine measured, each followed by
  // its operation to its end. The second is sent when the first has ended well and no profile is saved.
  const sync = command<Operation>();
  const sendSync = (): void => void sync.run(() => fire.send('/fire/v1/kb/sync', {}, null));
  // The release's model candidates, fetched only when the person asks (D-F13-100).
  const candidates = command<Operation>();
  const sendCandidates = (): void => void candidates.run(() => fire.send('/fire/v1/kb/candidates', {}, null));
  const [starting, setStarting] = createSignal(false);
  const start = (): void => {
    setStarting(true);
    if (now().kbSynced) measureAfterStart();
    else sendSync();
  };
  function measureAfterStart(): void {
    setStarting(false);
    if (!now().profileSaved && serves('profile_save') === true) void fire.send('/fire/v1/machine/profile', {}, null);
  }
  createEffect(() => {
    if (!starting()) return;
    // The sync this press asked for, by its id: an older one that ended is not this one.
    const asked = sync.state();
    if (asked.kind === 'failed') {
      setStarting(false);
      return;
    }
    if (asked.kind !== 'asked') return;
    const operation = statusDocument()?.operation;
    if (operation?.op_id !== asked.document.op_id || operation.state === 'running') return;
    if (operation.state === 'failed') setStarting(false);
    else untrack(measureAfterStart);
  });

  // The stream: events of the setup run, the operation in hand, and what the setup may do now.
  const [stream, setStream] = createSignal<StreamState>({ kind: 'connecting' });
  const [events, setEvents] = createSignal<StreamEvent[]>([]);
  const [said, setSaid] = createSignal('');
  const statusAnswered = createMemo(() => status() !== undefined);
  createEffect(() => {
    if (!statusAnswered()) return;
    untrack(listen);
  });
  function listen(): void {
    let wasDown = false;
    // Whether a stream had opened before this one, and whether this one has opened yet: the reader
    // says `open` after every piece that arrives, and `connecting` before each new stream.
    let openedBefore = false;
    let opening = false;
    // The setup run was put down, and the server's `setup` words that follow have not come yet (D-F13-93).
    let putDown = false;
    const reader = openStream(
      {
        state(state) {
          setStream(state);
          if (state.kind === 'connecting') opening = true;
          if (state.kind === 'waiting') wasDown = true;
          if (state.kind === 'open' && opening) {
            // Fire is answering again, and may not be the process it was; or the stream reached its
            // lifetime, and what was published between the two streams is not sent again: either
            // way everything is read anew (D-F13-19, D-F13-93).
            if (wasDown || openedBefore) readAgain();
            wasDown = false;
            opening = false;
            openedBefore = true;
          }
        },
        event(event) {
          batch(() => heard(event));
        }
      },
      options()
    );
    function heard(event: StreamEvent): void {
      // What arrived is what the setup did. A document as it stood and the machine's readings are the dashboard's:
      // listed here, one every ten seconds, they would push the run's own events out of the list (D-F13-103).
      if (!NOT_OF_A_SETUP.includes(event.event)) setEvents((kept) => [...kept, event].slice(-EVENTS_KEPT));
      if (event.event === 'setup') {
        // The server's words after it put the run down come once it has started what the run set up
        // (F12 D-F12-64, D-F12-68): everything is read again then, not only `status`.
        if (putDown) {
          putDown = false;
          readAgain();
        } else {
          setStatusReading((n) => n + 1);
          // A checkpoint can return an approved run to REVIEW without ever leaving it.
          // The closing setup event follows its journal note even in that case.
          if (runDocument()?.state === 'REVIEW') setRunReading((n) => n + 1);
        }
      }
      if (event.event === 'operation') {
        // An operation that ended changed what the documents say: everything is read again.
        let ended = false;
        try {
          ended = (JSON.parse(event.data) as { state?: unknown }).state !== 'running';
        } catch {
          ended = false;
        }
        if (ended) readAgain();
        else setStatusReading((n) => n + 1);
      }
      const runEvent = asRunEvent(event);
      if (runEvent === undefined) return;
      if (runEvent.run_id === setupRun()) {
        if (runEvent.type === 'state_entered' && PUT_DOWN.includes(runEvent.state)) {
          // Fire no longer carries the run: what it changed is on disk, and is read again (D-F13-93).
          putDown = true;
          readAgain();
        } else setRunReading((n) => n + 1);
        if (runEvent.type === 'state_entered') setSaid(words.page.entered({ state: runEvent.state }));
        if (runEvent.type === 'step_finished') setSaid(words.page.actionEnded({ n: String(runEvent.n), result: runEvent.result }));
      }
      if (runEvent.type === 'review_ready') setStatusReading((n) => n + 1);
    }
    onCleanup(() => reader.stop());
  }

  const holds = (): Holds => {
    const held: Holds = {};
    const kbOutcome = kb();
    if (kbOutcome?.kind === 'document' && kbOutcome.document.release !== null && kbOutcome.document.release !== undefined) {
      held.knowledge = words.steps.release({ n: String(kbOutcome.document.release) });
    }
    const brainsOutcome = brains();
    if (brainsOutcome?.kind === 'document' && brainsOutcome.document.selected) {
      held.brain = <Term name="BrainKind" word={brainsOutcome.document.selected.kind} />;
    }
    const classOutcome = hardwareClass();
    if (classOutcome?.kind === 'document' && classOutcome.document.hardware_class) held.machine = <Id>{classOutcome.document.hardware_class}</Id>;
    const record = runDocument();
    if (record?.intent) held['what-for'] = <Term name="Intent" word={record.intent} />;
    return held;
  };

  const runIntent = (): Intent | undefined => runDocument()?.intent ?? undefined;
  const at = (step: Step): number => STEPS.indexOf(step) + 1;

  return (
    <FireProvider value={fire}>
      <header>
        <p class="product">{words.product}</p>
        <h1>{words.page.title}</h1>
        <p class="lede">{words.page.lede}</p>
        <p class="actions">
          <button type="button" onClick={readAgain}>
            {words.readAgain}
          </button>
          <span class="quiet">
            {words.lastRead} <time datetime={readAt()}>{moment(readAt())}</time>
          </span>
        </p>
      </header>
      <div class="setup">
        <nav aria-label={words.steps.label} class="steps">
          {/* A way past the list to the step shown (D-F13-89, WCAG 2.4.1); the address keeps no fragment (D-F13-32). */}
          <p class="to-step">
            <a
              href="#step-heading"
              onClick={(event) => {
                event.preventDefault();
                toHeading();
              }}
            >
              {words.page.toStep({ name: words.steps.numbered({ n: String(at(shown())), name: words.steps.names[shown()] }) })}
            </a>
          </p>
          <Timeline open={open()} shown={shown()} holds={holds()} onShow={show} />
        </nav>
        <main class="canvas" aria-labelledby="step-heading">
          <h2 id="step-heading" tabindex="-1">
            {words.steps.numbered({ n: String(at(shown())), name: words.steps.names[shown()] })}
          </h2>
          <Show when={shown() !== open()}>
            <p class="quiet">
              {words.page.reading}{' '}
              <button type="button" onClick={() => show(open())}>
                {words.page.backTo({ name: words.steps.names[open()] })}
              </button>
            </p>
          </Show>
          <Inside level={2}>
            {/* Until status is a document, where the setup stands is not known: the canvas says why. */}
            <Show when={statusDocument() === undefined}>
              <Shown outcome={status()}>{() => null}</Shown>
            </Show>
            <Show when={statusDocument() !== undefined && shown() === 'welcome'}>
              <WelcomeCard onStart={serves('kb_sync') === true ? start : undefined} starting={starting()} servesSharing={serves('sharing')} sharing={sharing()} />
            </Show>
            <Show when={shown() === 'knowledge'}>
              <KnowledgeCard kb={kb()} status={status()} operation={statusDocument()?.operation} sync={{ state: sync.state(), send: sendSync }} candidates={{ state: candidates.state(), send: sendCandidates }} />
            </Show>
            <Show when={shown() === 'brain'}>
              <BrainCard brains={brains()} setup={statusDocument()?.setup} run={runDocument()} operation={statusDocument()?.operation} />
            </Show>
            <Show when={shown() === 'machine'}>
              <MachineCard
                machine={machine()}
                hardwareClass={hardwareClass()}
                classServed={serves('machine_class')}
                profileSaved={now().profileSaved}
                operation={statusDocument()?.operation}
                run={runDocument()}
                device={device()}
                onDevice={setDevice}
              />
            </Show>
            <Show when={shown() === 'what-for'}>
              <WhatForCard
                catalogue={catalogue()}
                workloads={workloads()}
                setup={statusDocument()?.setup}
                choices={choices()}
                onChoices={setChoices}
                device={device()}
                runIntent={runIntent()}
                measured={measured()}
                operation={statusDocument()?.operation}
              />
              <CatalogueSection catalogue={catalogue()} />
            </Show>
            <Show when={shown() === 'review'}>
              <Show when={setupRun()} fallback={<p>{words.page.noRun}</p>}>
                <ReviewCard
                  review={review()}
                  plan={plan()}
                  run={runDocument()}
                  journal={journal()}
                  setup={statusDocument()?.setup}
                  intent={choices().intent}
                  workload={choices().workload}
                  model={choices().model}
                />
              </Show>
            </Show>
            <Show when={shown() === 'setting-up'}>
              <Show when={setupRun()} fallback={<p>{words.page.noRun}</p>}>
                <SettingUpCard
                  run={runDocument()}
                  review={review()?.kind === 'document' ? (review() as { document: Review }).document : undefined}
                  setup={statusDocument()?.setup}
                  events={events()}
                />
                <Show when={runDocument()?.state === 'FAILED' && offered(statusDocument()?.setup, 'undo')}>
                  <UndoCard operation={statusDocument()?.operation} />
                </Show>
              </Show>
            </Show>
            <Show when={shown() === 'measured'}>
              <MeasuredCard
                served={serves('run_tuning')}
                runOpen={setupRun() !== undefined}
                servesServing={serves('services')}
                tuning={tuning()}
                bench={bench()}
                services={services()}
                active={active()}
              />
            </Show>
            <Show when={shown() === 'ready'}>
              <ReadyCard endpoint={statusDocument()?.endpoint} />
              <UndoCard operation={statusDocument()?.operation} />
              <Show when={serves('sharing') === true} fallback={<p class="quiet">{words.page.sharesNothing}</p>}>
                <Shown outcome={sharing()}>
                  {(document) => (
                    <>
                      <SharingState status={document} />
                      <p class="quiet">
                        <Prose text={words.sharing.changeWhere} />
                      </p>
                    </>
                  )}
                </Shown>
              </Show>
            </Show>
            <Show when={shown() === 'plan-again'}>
              <PlanAgainCard setup={statusDocument()?.setup} run={runDocument()} />
            </Show>
          </Inside>
        </main>
        <aside class="run-events" aria-label={words.page.eventsLabel}>
          <Inside level={1}>
            <StreamSection state={stream()} events={events()} />
          </Inside>
        </aside>
      </div>
      <p class="visually-hidden" aria-live="polite">
        {said()}
      </p>
      <footer>
        <details class="this-fire">
          <summary>{words.fire.heading}</summary>
          <Inside level={2}>
            <StatusSection status={status()} />
          </Inside>
        </details>
        <p>{words.footer}</p>
        <p>{words.rounding}</p>
      </footer>
    </FireProvider>
  );
}
