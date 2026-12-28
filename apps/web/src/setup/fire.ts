// SPDX-License-Identifier: Apache-2.0
// What a card is handed to talk to Fire with (spec F13, D-F13-33): reading a document, sending a
// command the server offers, and asking whether the server serves a feature. A card never builds
// an address or a request of its own; it names a route of the generated tables.

import { createContext, createSignal, useContext, type Accessor } from 'solid-js';

import type { DocumentRoute, Outcome, RouteParameters, RouteQuery } from '../shared/api/client';
import type { Routes, WritingRoute, Writes } from '../shared/api/fire-v1.gen';

export interface Fire {
  read<R extends DocumentRoute>(route: R, parameters?: RouteParameters, query?: RouteQuery): Promise<Outcome<Routes[R]>>;
  /** Sends a command; whatever the answer, the page then reads what changed. */
  send<R extends WritingRoute>(
    route: R,
    parameters: RouteParameters,
    body: Writes[R]['body'],
    options?: { idempotencyKey?: string }
  ): Promise<Outcome<Writes[R]['answer']>>;
  /** Whether `status.api_features` names a feature; `undefined` while status is being read. */
  serves(feature: string): boolean | undefined;
  /** Counts the readings: a card's own document is read again when it changes. */
  reading: Accessor<number>;
}

const FireContext = createContext<Fire>();

export const FireProvider = FireContext.Provider;

export function useFire(): Fire {
  const fire = useContext(FireContext);
  if (fire === undefined) throw new Error('a card is drawn outside the setup view');
  return fire;
}

/** Where one command a person pressed stands: not sent, on its way, asked, or not taken. */
export type Sent<T> =
  | { kind: 'idle' }
  | { kind: 'sending' }
  | { kind: 'asked'; document: T }
  | { kind: 'failed'; outcome: Exclude<Outcome<T>, { kind: 'document' }> };

/**
 * One command a person sends from a card, and where it stands. "Asked" is all a `202` says
 * (D-F13-33): what came of it is read from the documents and the events that follow.
 */
export function command<T>(): { state: Accessor<Sent<T>>; run: (sending: () => Promise<Outcome<T>>) => Promise<Outcome<T>> } {
  const [state, setState] = createSignal<Sent<T>>({ kind: 'idle' });
  return {
    state,
    async run(sending) {
      setState({ kind: 'sending' });
      const outcome = await sending();
      setState(outcome.kind === 'document' ? { kind: 'asked', document: outcome.document } : { kind: 'failed', outcome });
      return outcome;
    }
  };
}
