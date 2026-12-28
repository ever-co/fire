// SPDX-License-Identifier: Apache-2.0
// The page's own session (spec F13, D-F13-32; spec F12, D-F12-54).
//
// The only module that reads the address's fragment, and the only one that names the header a
// credential travels in. The page is opened at `/#launch=<token>`: the fragment is read and
// removed from the address bar and from the history entry before anything is drawn, the launch
// token is presented once at `POST /fire/v1/sessions`, and the session token it opens is kept in
// a variable of this module — not in the document, not in storage, not in an address, never
// logged. A `401` from Fire ends the session; from then on the page sends nothing.
//
// A page opened without a fragment, or reloaded, has no session of its own. Its first request goes
// without one: the development forwarder adds its own (D-F13-10) and the page reads as in M2, and
// Fire itself answers `401`, which is the state that says how to open the page again.

import { createSignal } from 'solid-js';

/** Where the page stands with Fire. */
export type SessionState =
  /** No session of its own: no fragment was there. Requests go without one. */
  | { kind: 'unsigned' }
  /** The launch token is being presented. */
  | { kind: 'opening' }
  /** The page holds a session. */
  | { kind: 'open' }
  /**
   * The page has no session and asks for nothing more: the launch token was refused or could not
   * be presented, Fire answered `401` to a session it had opened (`lost`), or to a page that never
   * had one — reloaded, or opened by its address alone (`none`).
   */
  | { kind: 'ended'; why: Ended };

export type Ended = 'refused' | 'unreachable' | 'lost' | 'none';

const [state, setState] = createSignal<SessionState>({ kind: 'unsigned' });
/** Where the page stands with Fire, as a signal the page draws from. */
export const sessionState = state;

/** The launch token, between reading the fragment and presenting it. */
let launch: string | undefined;
/** The session token. Held here and nowhere else. */
let token: string | undefined;

/** The route that opens a session, and its answer when it does (F12 D-F12-14). */
const SESSIONS = '/fire/v1/sessions';
const OPENED = 201;
/** The fragment's one field. */
const LAUNCH = /^#launch=([A-Za-z0-9_-]{1,256})$/;

/**
 * Reads the fragment and removes it from the address and the history entry at once, whether or
 * not it holds a token, and whether or not that token is any good. Called once, before anything
 * is drawn. Answers whether the page was opened with a launch token.
 */
export function takeFragment(where: { location: Pick<Location, 'hash' | 'pathname' | 'search'>; history: Pick<History, 'replaceState' | 'state'> }): boolean {
  const fragment = where.location.hash;
  if (fragment !== '') where.history.replaceState(where.history.state, '', `${where.location.pathname}${where.location.search}`);
  launch = LAUNCH.exec(fragment)?.[1];
  if (launch !== undefined) setState({ kind: 'opening' });
  return launch !== undefined;
}

/**
 * Presents the launch token, once, and keeps the session it opens. A page with no launch token
 * presents nothing. Any answer but a session ends the page's session: the token is spent either
 * way, and the no-session state says how to open the page again.
 */
export async function openSession(options: { fetch?: typeof fetch } = {}): Promise<SessionState> {
  const presented = launch;
  launch = undefined;
  if (presented === undefined) return state();
  let response: Response;
  try {
    response = await (options.fetch ?? fetch)(SESSIONS, {
      method: 'POST',
      headers: { accept: 'application/json', authorization: `Bearer ${presented}` },
      credentials: 'omit',
      redirect: 'error',
      cache: 'no-store',
      referrerPolicy: 'no-referrer'
    });
  } catch {
    return end('unreachable');
  }
  let opened: unknown;
  try {
    opened = JSON.parse(await response.text()) as unknown;
  } catch {
    opened = undefined;
  }
  const session = typeof opened === 'object' && opened !== null ? (opened as { session_token?: unknown }).session_token : undefined;
  if (response.status !== OPENED || typeof session !== 'string') return end('refused');
  token = session;
  setState({ kind: 'open' });
  return state();
}

function end(why: Ended): SessionState {
  token = undefined;
  launch = undefined;
  setState({ kind: 'ended', why });
  return state();
}

/** The headers of a request, with the session when the page holds one. */
export function signed(headers: Record<string, string>): Record<string, string> {
  return token === undefined ? headers : { ...headers, authorization: `Bearer ${token}` };
}

/** Whether the page may send a request: not once its session has ended. */
export function maySend(): boolean {
  return state().kind !== 'ended';
}

/**
 * Reads what an answer says about the session: Fire's `401` ends it. The forwarder's own
 * answers never carry `401`, so one that does is Fire's (through the forwarder in development).
 */
export function answered(status: number): void {
  if (status === 401) end(token === undefined ? 'none' : 'lost');
}

/** For tests: back to a page that was just loaded. */
export function resetSession(): void {
  token = undefined;
  launch = undefined;
  setState({ kind: 'unsigned' });
}
