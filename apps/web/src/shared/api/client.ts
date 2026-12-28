// SPDX-License-Identifier: Apache-2.0
// One `GET`, one `POST`, four outcomes (spec F13, D-F13-17, D-F13-51).
//
// This is the only place an address is made. It is always a route of the generated tables, with
// at most the path parameters the route declares, each matching the server's own pattern, and a
// query only of the parameters the route declares, each value one the contract allows. No
// fragment, and never a credential in an address: the session travels in a header that
// `session.ts` alone sets (D-F13-32).

import { routes, writes, type ErrorBody, type Routes, type WritingRoute, type Writes } from './fire-v1.gen';
import { isForwarderDocument, isForwarderRefusal, type ForwarderReason } from './forwarder-document';
import { answered, maySend, signed } from './session';

/** A refusal, in the words of whoever refused. */
export interface Refusal {
  /** Fire itself, or the development forwarder in front of it. */
  by: 'fire' | 'forwarder';
  status: number;
  /** Fire's class of failure. The forwarder has none. */
  code: string | null;
  /** The stable code of the exact cause, where one was given. */
  reason: string | null;
  /** The sentence that was sent. Shown as it is, never paraphrased. */
  message: string;
  /** The number `fire` exits with for the same refusal, so the page and the command line can be told apart by nothing (D-F13-46). */
  exitCode?: number | null;
  /** What holds what was asked for: an operation's or a run's id (F12 D-F12-62). */
  holder?: string | null;
  /** The process that holds the state lock (F12 D-F12-60). */
  holderPid?: number | null;
}

export type Outcome<T> =
  | { kind: 'document'; document: T }
  | { kind: 'refused'; refusal: Refusal }
  | { kind: 'unreachable'; saidBy: 'forwarder' | 'browser'; reason: ForwarderReason | null; message: string | null }
  | { kind: 'unexpected'; status: number };

/** A route that answers `GET` with a JSON document. */
export type DocumentRoute = keyof Routes;
/** Any route that answers `GET`, the stream included. */
export type AnyRoute = keyof typeof routes;

/** The values of a route's path parameters. Today the only one is a run's id. */
export type RouteParameters = Readonly<Record<string, string>>;
/** The values of a route's query parameters, by name. */
export type RouteQuery = Readonly<Record<string, string | undefined>>;

/** One query parameter as the generated table declares it. */
export interface QueryParameter {
  name: string;
  required: boolean;
  /** The words a value may be, when the parameter is one of the contract's vocabularies. */
  words: readonly string[] | null;
  /** The pattern a value must match, when it is not. */
  pattern: string | null;
}

/**
 * The query of an address, from the parameters a route declares and nothing else: `''` when no
 * value was given, `null` when a name is not declared, a needed value is missing, or a value is
 * not one the contract allows. So nothing the page did not mean to send can reach an address.
 */
export function queryOf(declared: readonly QueryParameter[], query: RouteQuery): string | null {
  for (const name of Object.keys(query)) {
    if (query[name] !== undefined && !declared.some((one) => one.name === name)) return null;
  }
  const pairs: string[] = [];
  for (const one of declared) {
    const value = query[one.name];
    if (value === undefined) {
      if (one.required) return null;
      continue;
    }
    const allowed = one.words !== null ? one.words.includes(value) : one.pattern !== null && new RegExp(one.pattern).test(value);
    if (!allowed) return null;
    pairs.push(`${one.name}=${encodeURIComponent(value)}`);
  }
  return pairs.length === 0 ? '' : `?${pairs.join('&')}`;
}

export type Fetch = typeof fetch;

/**
 * The address of a route, or `null` when a parameter is missing or is not what the server's own
 * pattern for it allows. Nothing is ever joined to an address that has not passed that pattern.
 */
export function address(route: AnyRoute, parameters: RouteParameters = {}, query: RouteQuery = {}): string | null {
  const path = filled(route, routes[route].parameters, parameters);
  if (path === null) return null;
  const asked = queryOf(routes[route].query, query);
  return asked === null ? null : `${path}${asked}`;
}

/** A path with its parameters put in, each only when it matches the server's pattern for it. */
function filled(route: string, declared: readonly { name: string; pattern: string }[], parameters: RouteParameters): string | null {
  let path = route;
  for (const parameter of declared) {
    const value = parameters[parameter.name];
    if (value === undefined || !new RegExp(parameter.pattern).test(value)) return null;
    path = path.replace(`{${parameter.name}}`, value);
  }
  return path;
}

function isErrorBody(value: unknown): value is ErrorBody {
  if (typeof value !== 'object' || value === null) return false;
  const { code, message } = value as { code?: unknown; message?: unknown };
  return typeof code === 'string' && typeof message === 'string';
}

/** What a response that is not the wanted document is: a refusal, unreachable, or unexpected. */
export function classify(status: number, body: unknown): Exclude<Outcome<never>, { kind: 'document' }> {
  if (isForwarderDocument(body)) {
    const { reason, message } = body.forwarder;
    if (isForwarderRefusal(reason)) {
      return { kind: 'refused', refusal: { by: 'forwarder', status, code: null, reason, message } };
    }
    return { kind: 'unreachable', saidBy: 'forwarder', reason, message };
  }
  const error = typeof body === 'object' && body !== null ? (body as { error?: unknown }).error : undefined;
  if (isErrorBody(error)) {
    return {
      kind: 'refused',
      refusal: {
        by: 'fire',
        status,
        code: error.code,
        reason: error.reason ?? null,
        message: error.message,
        exitCode: typeof error.exit_code === 'number' ? error.exit_code : null,
        holder: error.holder ?? null,
        holderPid: error.holder_pid ?? null
      }
    };
  }
  return { kind: 'unexpected', status };
}

/** What every request of the view sends, and nothing more. */
export function requestInit(accept: string, signal: AbortSignal | undefined): RequestInit {
  return {
    method: 'GET',
    // The session, where the page holds one (D-F13-32); nothing else of the browser's.
    headers: signed({ accept }),
    // No cookie is ever sent, no redirect is ever followed, and nothing is kept.
    credentials: 'omit',
    redirect: 'error',
    cache: 'no-store',
    referrerPolicy: 'no-referrer',
    ...(signal === undefined ? {} : { signal })
  };
}

/** Reads a body as JSON. `undefined` when it is not JSON. */
export async function json(response: Response): Promise<unknown> {
  try {
    return JSON.parse(await response.text()) as unknown;
  } catch {
    return undefined;
  }
}

/** Reads one route's document. It never throws: every way a request can end is an outcome. */
export async function get<R extends DocumentRoute>(
  route: R,
  parameters: RouteParameters = {},
  options: { fetch?: Fetch; signal?: AbortSignal; query?: RouteQuery } = {}
): Promise<Outcome<Routes[R]>> {
  const path = address(route, parameters, options.query);
  // Once the session has ended the page asks for nothing more: the request is not sent.
  if (path === null || !maySend()) return { kind: 'unexpected', status: 0 };
  let response: Response;
  try {
    response = await (options.fetch ?? fetch)(path, requestInit('application/json', options.signal));
  } catch {
    return { kind: 'unreachable', saidBy: 'browser', reason: null, message: null };
  }
  answered(response.status);
  const body = await json(response);
  if (response.ok && body !== undefined && !isForwarderDocument(body)) {
    return { kind: 'document', document: body as Routes[R] };
  }
  return classify(response.status, body);
}

/** What a writing route of the generated table declares. */
export interface WriteDeclared {
  body: string | null;
  answer?: string | null;
  answers: readonly number[];
  idempotencyKey: { required: boolean; pattern: string } | null;
  parameters: readonly { name: string; pattern: string }[];
}

/**
 * Sends one command (D-F13-51): to a route the table declares, with the route's own body type,
 * `Content-Type: application/json`, the idempotency key where the route takes one, and the
 * session. The answer is classified as a `GET`'s is; `202` is a document like `200`: "asked",
 * not "done" (D-F13-33). It never throws, and it never sends a command again by itself.
 */
export function post<R extends WritingRoute>(
  route: R,
  parameters: RouteParameters,
  body: Writes[R]['body'],
  options: { fetch?: Fetch; idempotencyKey?: string } = {}
): Promise<Outcome<Writes[R]['answer']>> {
  return write<Writes[R]['answer']>(route, writes[route] as WriteDeclared, parameters, body, options);
}

/** `post` over one declared route; apart for its tests, which name routes the contract may not have yet. */
export async function write<T>(
  route: string,
  declared: WriteDeclared,
  parameters: RouteParameters,
  body: unknown,
  options: { fetch?: Fetch; idempotencyKey?: string } = {}
): Promise<Outcome<T>> {
  const path = filled(route, declared.parameters, parameters);
  const key = options.idempotencyKey;
  const wanted = declared.idempotencyKey;
  const keyFits = wanted === null ? key === undefined : key === undefined ? !wanted.required : new RegExp(wanted.pattern).test(key);
  const bodyFits = (declared.body === null) === (body === null);
  // A parameter or key the server would refuse, a body where none is taken or none where one is,
  // or a session that has ended: the command is not sent.
  if (path === null || !keyFits || !bodyFits || !maySend()) return { kind: 'unexpected', status: 0 };
  const headers: Record<string, string> = { accept: 'application/json' };
  if (body !== null) headers['content-type'] = 'application/json';
  if (key !== undefined) headers['idempotency-key'] = key;
  let response: Response;
  try {
    response = await (options.fetch ?? fetch)(path, {
      method: 'POST',
      headers: signed(headers),
      ...(body === null ? {} : { body: JSON.stringify(body) }),
      credentials: 'omit',
      redirect: 'error',
      cache: 'no-store',
      referrerPolicy: 'no-referrer'
    });
  } catch {
    return { kind: 'unreachable', saidBy: 'browser', reason: null, message: null };
  }
  answered(response.status);
  const answer = await json(response);
  if (declared.answers.includes(response.status) && answer !== undefined && !isForwarderDocument(answer)) {
    return { kind: 'document', document: answer as T };
  }
  return classify(response.status, answer);
}
