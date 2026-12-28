// SPDX-License-Identifier: Apache-2.0
// The dashboard (spec F14): nine pages that show, live, what Fire on this machine serves, holds,
// has measured and is set to do, and let a person act on it where the server offers the act.
//
// The area holds the application's one event stream (D-F13-9, D-F14-7) and the status: a page
// reads its own documents when it opens, when the person reads again, and when an event says they
// changed. Which page is open is a signal, never an address (D-F14-2): choosing one moves focus to
// its heading, and nothing is written to `location` or `history`.

import { batch, createEffect, createMemo, createResource, createSignal, For, Match, on, onCleanup, Switch, untrack, type JSX } from 'solid-js';

import { board as words } from '../i18n/locale';
import { get, post, type DocumentRoute, type Fetch, type Outcome, type RouteParameters, type RouteQuery } from '../shared/api/client';
import type { Routes, Status } from '../shared/api/fire-v1.gen';
import { openStream, type StreamEvent, type StreamState } from '../shared/api/stream';
import { moment } from '../shared/format';
import { FireProvider, type Fire } from '../setup/fire';
import { Inside } from '../setup/sections/Section';
import { BoardProvider, Listeners, PAGES, type Board, type Page } from './board';
import { URGENT, type Alert } from './parts/Alert';
import { PAGE_HEADING_LEVEL } from './parts/limits';
import { BenchmarksPage } from './pages/Benchmarks';
import { ConnectPage } from './pages/Connect';
import { ModelsPage } from './pages/Models';
import { OverviewPage } from './pages/Overview';
import { RunsPage } from './pages/Runs';
import { ServicesPage } from './pages/Services';
import { SettingsPage } from './pages/Settings';
import { SystemPage } from './pages/System';
import { UsagePage } from './pages/Usage';

/** The alerts of a status, where the server raises them; none from a server older than M7. */
export function alertsOf(status: Status | undefined): Alert[] {
  return status?.alerts ?? [];
}

/** Whether an event of the stream says an operation ended. */
function ended(event: StreamEvent): boolean {
  try {
    return (JSON.parse(event.data) as { state?: unknown }).state !== 'running';
  } catch {
    return false;
  }
}

/** A document an event carried whole, or `undefined` when it is not one. */
function carried<T>(event: StreamEvent): T | undefined {
  try {
    const data = JSON.parse(event.data) as unknown;
    return typeof data === 'object' && data !== null ? (data as T) : undefined;
  } catch {
    return undefined;
  }
}

export function Dashboard(props: {
  fetch?: Fetch;
  /** The page open first. */
  page?: Page;
  /** Opens the setup area: a person's choice (D-F14-1). */
  onSetup: () => void;
}): JSX.Element {
  const options = (): { fetch?: Fetch } => (props.fetch === undefined ? {} : { fetch: props.fetch });
  const [reading, setReading] = createSignal(1);
  const [statusReading, setStatusReading] = createSignal(1);
  const [readAt, setReadAt] = createSignal(new Date().toISOString());
  const readAgain = (): void => {
    setReading((n) => n + 1);
    setReadAt(new Date().toISOString());
  };

  const read = <R extends DocumentRoute>(route: R, parameters?: RouteParameters, query?: RouteQuery): Promise<Outcome<Routes[R]>> =>
    get(route, parameters, { ...options(), ...(query === undefined ? {} : { query }) });

  const [statusRead] = createResource(
    () => ({ all: reading(), status: statusReading() }),
    () => read('/fire/v1/status')
  );
  // The status as the server last said it: the newest answer, or the newest `status` event since.
  const [status, setStatus] = createSignal<Outcome<Status>>();
  createEffect(() => {
    const outcome = statusRead();
    if (outcome !== undefined) setStatus(outcome);
  });
  const document = (): Status | undefined => {
    const outcome = status();
    return outcome?.kind === 'document' ? outcome.document : undefined;
  };
  const serves = (feature: string): boolean | undefined => {
    const outcome = status();
    if (outcome === undefined) return undefined;
    return outcome.kind === 'document' ? outcome.document.api_features.includes(feature) : undefined;
  };

  const fire: Fire = {
    read,
    async send(route, parameters, body, sendOptions = {}) {
      const outcome = await post(route, parameters, body, { ...options(), ...sendOptions });
      // Taken: the open page reads what it shows again, nothing assumed (D-F14-8). Not taken: Fire
      // changed nothing the part shows, so only the status is read again — what Fire is doing now —
      // and the part keeps Fire's answer in view beside the act (D-F14-38).
      if (outcome.kind === 'document') readAgain();
      else setStatusReading((n) => n + 1);
      return outcome;
    },
    serves,
    reading
  };

  // The page that is open, and the place a page was opened at.
  const [page, setPage] = createSignal<Page>(props.page ?? 'overview');
  const toHeading = (): void => queueMicrotask(() => globalThis.document.getElementById('page-heading')?.focus());
  const openPage = (next: Page): void => {
    setPage(next);
    toHeading();
  };

  // What is said to a screen reader: an alert that arrives, once (D-F14-22).
  const [said, setSaid] = createSignal('');
  const [urgent, setUrgent] = createSignal('');
  const seen = new Set<string>();
  let first = true;
  createEffect(
    on(document, (now) => {
      if (now === undefined) return;
      for (const alert of alertsOf(now)) {
        const key = `${alert.code} ${alert.since}`;
        if (seen.has(key)) continue;
        seen.add(key);
        if (first) continue;
        if (URGENT.includes(alert.code)) setUrgent(alert.sentence);
        else setSaid(alert.sentence);
      }
      first = false;
    })
  );

  // The one stream (D-F14-7): the status is drawn from its events where the server sends them, and
  // read again where it does not; every other event is handed to the pages that listen for it.
  const listeners = new Listeners();
  const [stream, setStream] = createSignal<StreamState>({ kind: 'connecting' });
  // A memo, so that the stream is opened once — when the status is first answered — and not again
  // at every status after it: an effect that followed the status itself gave the open reader up
  // each time a `status` event arrived, and lost whatever Fire said before the next one opened.
  const statusAnswered = createMemo((): boolean => status() !== undefined);
  createEffect(
    on(statusAnswered, (answered) => {
      if (answered) untrack(listen);
    })
  );
  function listen(): void {
    let wasDown = false;
    let openedBefore = false;
    let opening = false;
    const reader = openStream(
      {
        state(state) {
          setStream(state);
          if (state.kind === 'connecting') opening = true;
          if (state.kind === 'waiting') wasDown = true;
          if (state.kind === 'open' && opening) {
            // Fire answers again, or a stream that lived its time was opened anew: what was said in
            // between is not sent again, so everything is read again (D-F13-19).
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
      if (event.event === 'status') {
        const now = carried<Status>(event);
        if (now !== undefined && Array.isArray(now.api_features)) setStatus({ kind: 'document', document: now });
      }
      if (event.event === 'setup' && serves('status_events') !== true) setStatusReading((n) => n + 1);
      if (event.event === 'operation') {
        if (ended(event)) readAgain();
        else if (serves('status_events') !== true) setStatusReading((n) => n + 1);
      }
      listeners.hand(event);
    }
    onCleanup(() => reader.stop());
  }

  const board: Board = {
    fire,
    status,
    document,
    stream,
    on: (name, listener) => listeners.join(name, listener),
    openSetup: () => props.onSetup(),
    openPage
  };

  return (
    <FireProvider value={fire}>
      <BoardProvider value={board}>
        <header>
          <p class="product">{words.product}</p>
          <h1>{words.title}</h1>
          <p class="lede">{words.lede}</p>
          <p class="actions">
            <button type="button" onClick={readAgain}>
              {words.readAgain}
            </button>
            <span class="quiet">
              {words.lastRead} <time datetime={readAt()}>{moment(readAt())}</time>
            </span>
          </p>
          <p class="quiet live">
            <Switch fallback={words.live.closed}>
              <Match when={stream().kind === 'open'}>{words.live.open}</Match>
              <Match when={stream().kind === 'connecting'}>{words.live.connecting}</Match>
              <Match when={stream().kind === 'waiting'}>{words.live.waiting}</Match>
            </Switch>
          </p>
        </header>
        <div class="dashboard">
          <nav aria-label={words.pagesLabel} class="pages">
            <ul>
              <For each={PAGES}>
                {(one) => (
                  <li>
                    <button type="button" aria-current={page() === one ? 'page' : undefined} onClick={() => openPage(one)}>
                      {words.pages[one]}
                    </button>
                  </li>
                )}
              </For>
            </ul>
          </nav>
          <main class="canvas" aria-labelledby="page-heading">
            <h2 id="page-heading" tabindex="-1">
              {words.pages[page()]}
            </h2>
            <Inside level={PAGE_HEADING_LEVEL}>
              <Switch>
                <Match when={page() === 'overview'}>
                  <OverviewPage />
                </Match>
                <Match when={page() === 'models'}>
                  <ModelsPage />
                </Match>
                <Match when={page() === 'services'}>
                  <ServicesPage />
                </Match>
                <Match when={page() === 'system'}>
                  <SystemPage />
                </Match>
                <Match when={page() === 'usage'}>
                  <UsagePage />
                </Match>
                <Match when={page() === 'benchmarks'}>
                  <BenchmarksPage />
                </Match>
                <Match when={page() === 'runs'}>
                  <RunsPage />
                </Match>
                <Match when={page() === 'connect'}>
                  <ConnectPage />
                </Match>
                <Match when={page() === 'settings'}>
                  <SettingsPage />
                </Match>
              </Switch>
            </Inside>
          </main>
        </div>
        <p class="visually-hidden" aria-live="polite">
          {said()}
        </p>
        <p class="visually-hidden" role="alert">
          {urgent()}
        </p>
        <footer>
          <p>{words.footer}</p>
        </footer>
      </BoardProvider>
    </FireProvider>
  );
}
