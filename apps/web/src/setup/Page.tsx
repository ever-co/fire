// SPDX-License-Identifier: Apache-2.0
// The page as Fire serves it (spec F13, D-F13-32): its session first, then the application's frame
// with its two areas (spec F14, D-F14-1) — or,
// when it has no session, the one state that says how to open it again and asks for nothing.

import { createSignal, onMount, Show, type JSX } from 'solid-js';

import { words } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import { openSession, sessionState, type Ended } from '../shared/api/session';
import { Prose } from '../shared/ui/pieces';
import { App } from '../App';

/** The no-session state: why there is none, and the two commands that open the page again. */
export function NoSession(props: { why: Ended }): JSX.Element {
  const w = words.noSession;
  return (
    <main class="no-session">
      <h1 tabindex="-1">{w.heading}</h1>
      <p class="lead">{w.why[props.why]}</p>
      <p>{w.how}</p>
      <p>
        <Prose text={w.open} />
      </p>
      <p>
        <Prose text={w.serve} />
      </p>
      <p class="quiet">{w.nothingMore}</p>
    </main>
  );
}

export function Page(props: { fetch?: Fetch }): JSX.Element {
  // The launch token was read from the fragment before anything was drawn (`main.tsx`); it is
  // presented now, and the setup view reads nothing until that is settled.
  const [settled, setSettled] = createSignal(false);
  onMount(() => {
    void openSession(props.fetch === undefined ? {} : { fetch: props.fetch }).then(() => setSettled(true));
  });
  const ended = (): Ended | undefined => {
    const now = sessionState();
    return now.kind === 'ended' ? now.why : undefined;
  };
  return (
    <Show when={ended()} fallback={<Show when={settled()}>{<App {...(props.fetch === undefined ? {} : { fetch: props.fetch })} />}</Show>}>
      {(why) => <NoSession why={why()} />}
    </Show>
  );
}
