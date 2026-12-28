// SPDX-License-Identifier: Apache-2.0
// The frame of the application (spec F14, D-F14-1; F13's frame, `AR-F13-F14-1`): two areas, Setup
// and the dashboard, both always reachable from the frame's navigation.
//
// When the page has its session it reads the status once and opens the area the rule of
// `dashboard/area.ts` gives for it; from then on the area changes only when the person chooses
// another (D-F14-25), so that a page never moves under a person's hands. One area is drawn at a
// time, and it holds the application's one event stream while it is open.

import { createResource, createSignal, For, Match, Show, Switch, type JSX } from 'solid-js';

import { frame as words } from './i18n/locale';
import { get, type Fetch } from './shared/api/client';
import { Dashboard } from './dashboard/Dashboard';
import { AREAS, areaFor, type Area } from './dashboard/area';
import { SetupView } from './setup/SetupView';

export function App(props: { fetch?: Fetch }): JSX.Element {
  const options = (): { fetch?: Fetch } => (props.fetch === undefined ? {} : { fetch: props.fetch });
  const [first] = createResource(() => get('/fire/v1/status', {}, options()));
  const [chosen, setChosen] = createSignal<Area>();
  // The person's choice, or else the rule over the first status. A status that could not be read
  // opens Setup, whose own reading of it then says why.
  const area = (): Area | undefined => {
    const picked = chosen();
    if (picked !== undefined) return picked;
    const outcome = first();
    if (outcome === undefined) return undefined;
    return outcome.kind === 'document' ? areaFor(outcome.document) : 'setup';
  };
  const choose = (next: Area): void => {
    setChosen(next);
    queueMicrotask(() => globalThis.document.querySelector<HTMLElement>('main h2[tabindex], main h1[tabindex]')?.focus());
  };
  return (
    <Show when={area()}>
      {(open) => (
        <>
          <nav class="areas" aria-label={words.label}>
            <ul>
              <For each={AREAS}>
                {(one) => (
                  <li>
                    <button type="button" aria-current={open() === one ? 'true' : undefined} onClick={() => choose(one)}>
                      {words[one]}
                    </button>
                  </li>
                )}
              </For>
            </ul>
          </nav>
          <Switch>
            <Match when={open() === 'setup'}>
              <SetupView {...options()} />
            </Match>
            <Match when={open() === 'dashboard'}>
              <Dashboard {...options()} onSetup={() => choose('setup')} />
            </Match>
          </Switch>
        </>
      )}
    </Show>
  );
}
