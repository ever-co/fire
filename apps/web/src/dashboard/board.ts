// SPDX-License-Identifier: Apache-2.0
// What a dashboard page is handed (spec F14, D-F14-4, D-F14-7): the setup view's way of talking
// to Fire (`Fire`: read, send, serves, reading), the status as the server last said it, the events
// of the application's one stream by name, and a way to open the setup area. A page builds no
// address and opens no stream of its own.

import { createContext, onCleanup, useContext, type Accessor } from 'solid-js';

import type { Outcome } from '../shared/api/client';
import type { Status } from '../shared/api/fire-v1.gen';
import type { StreamEvent, StreamState } from '../shared/api/stream';
import type { Fire } from '../setup/fire';

/** The nine pages, in the navigation's order (D-F14-2, spec §2). */
export const PAGES = ['overview', 'models', 'services', 'system', 'usage', 'benchmarks', 'runs', 'connect', 'settings'] as const;
export type Page = (typeof PAGES)[number];

/** Who listens for an event of the stream, by its name. */
export type Listener = (event: StreamEvent) => void;

export interface Board {
  fire: Fire;
  /** `GET /fire/v1/status`'s outcome, or the status a `status` event carried since. */
  status: Accessor<Outcome<Status> | undefined>;
  /** The status as a document, when it is one. */
  document: Accessor<Status | undefined>;
  stream: Accessor<StreamState>;
  /** Calls `listener` with every event of this name while the calling component lives. */
  on(name: string, listener: Listener): void;
  /** Opens the setup area (D-F14-1: a person's choice of area). */
  openSetup(): void;
  /** Opens another page of the dashboard, as its navigation does. */
  openPage(page: Page): void;
}

const BoardContext = createContext<Board>();

export const BoardProvider = BoardContext.Provider;

export function useBoard(): Board {
  const board = useContext(BoardContext);
  if (board === undefined) throw new Error('a dashboard page is drawn outside the dashboard');
  return board;
}

/** The listeners of each event's name, for the dashboard to call and the pages to join. */
export class Listeners {
  private readonly byName = new Map<string, Set<Listener>>();

  /** Adds a listener until the calling component is cleaned up. */
  join(name: string, listener: Listener): void {
    const set = this.byName.get(name) ?? new Set<Listener>();
    set.add(listener);
    this.byName.set(name, set);
    onCleanup(() => set.delete(listener));
  }

  /** Hands an event to everyone who listens for its name. */
  hand(event: StreamEvent): void {
    for (const listener of this.byName.get(event.event) ?? []) listener(event);
  }
}
