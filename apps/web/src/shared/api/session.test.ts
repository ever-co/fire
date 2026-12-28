// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The page's own session (spec F13, D-F13-32, A-F13-21): the fragment read and removed before
// the first request, the launch token presented once, the session token kept nowhere a person or
// another script could read it, and a page with no session asking for nothing more.

import { afterEach, describe, expect, it, vi } from 'vitest';

import { get, write, type WriteDeclared } from './client';
import { idempotencyKey } from './command';
import { maySend, openSession, sessionState, signed, takeFragment } from './session';
import { openStream } from './stream';

const LAUNCH = 'lch0123456789abcdefABCDEF_-0123456789abcdefABCDEF';
const SESSION = 'ses9876543210fedcbaFEDCBA_-9876543210fedcbaFEDCBA';
const STATUS = { state: 'new' };

/** The one answer Fire gives every request it does not take a token for (F12 D-F12-11). */
const unauthorised = (): Response =>
  new Response(JSON.stringify({ error: { code: 'unauthorised', exit_code: 41, message: 'A token is needed.' } }), {
    status: 401,
    headers: { 'content-type': 'application/json', 'www-authenticate': 'Bearer' }
  });
const json = (status: number, body: unknown): Response => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

interface Sent {
  path: string;
  method: string;
  headers: Record<string, string>;
  body: string | undefined;
  hashAtTheTime: string;
}

/** A Fire that answers by route, and writes down every request with the address bar as it was. */
function fire(answers: Record<string, () => Response>): { fetch: typeof fetch; sent: Sent[] } {
  const sent: Sent[] = [];
  const fetching = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
    sent.push({
      path,
      method: init?.method ?? 'GET',
      headers: { ...(init?.headers as Record<string, string> | undefined) },
      body: typeof init?.body === 'string' ? init.body : undefined,
      hashAtTheTime: window.location.hash
    });
    const answer = answers[path];
    return answer === undefined ? Promise.reject(new Error(`no answer for ${path}`)) : Promise.resolve(answer());
  };
  return { fetch: fetching as typeof fetch, sent };
}

const at = (address: string): void => window.history.replaceState(null, '', address);

afterEach(() => {
  at('/');
});

describe('the fragment', () => {
  it('is read and removed from the address and the history entry at once', () => {
    at('/#launch=' + LAUNCH);
    const length = window.history.length;
    expect(takeFragment(window)).toBe(true);
    expect(window.location.hash).toBe('');
    expect(window.location.href.endsWith('/')).toBe(true);
    // Replaced, not pushed: going back does not bring the token back.
    expect(window.history.length).toBe(length);
    expect(sessionState()).toEqual({ kind: 'opening' });
  });

  it('is removed whether or not it holds a token, and one that is not a token opens nothing', () => {
    for (const fragment of ['#launch=', '#launch=has space', '#something-else', '#launch=' + LAUNCH + '&more=1']) {
      at('/' + fragment);
      expect(takeFragment(window), fragment).toBe(false);
      expect(window.location.hash).toBe('');
      expect(sessionState()).toEqual({ kind: 'unsigned' });
    }
  });
});

describe('the session', () => {
  it('is opened by presenting the launch token once, before any other request, and signs every request after', async () => {
    const fake = fire({ '/fire/v1/sessions': () => json(201, { session_token: SESSION, expires_in_s: 43_200 }), '/fire/v1/status': () => json(200, STATUS) });
    const logged = vi.spyOn(console, 'log');
    at('/#launch=' + LAUNCH);
    takeFragment(window);
    expect(await openSession({ fetch: fake.fetch })).toEqual({ kind: 'open' });
    expect(await get('/fire/v1/status', {}, { fetch: fake.fetch })).toEqual({ kind: 'document', document: STATUS });
    expect(fake.sent.map((one) => `${one.method} ${one.path}`)).toEqual(['POST /fire/v1/sessions', 'GET /fire/v1/status']);
    // The fragment was gone before the first request left.
    expect(fake.sent.every((one) => one.hashAtTheTime === '')).toBe(true);
    expect(fake.sent[0]?.headers['authorization']).toBe(`Bearer ${LAUNCH}`);
    expect(fake.sent[0]?.body).toBeUndefined();
    expect(fake.sent[1]?.headers['authorization']).toBe(`Bearer ${SESSION}`);
    // Presented once: a second call has nothing left to present.
    await openSession({ fetch: fake.fetch });
    expect(fake.sent.filter((one) => one.path === '/fire/v1/sessions').length).toBe(1);
    // Neither token is anywhere a person or another script reads.
    for (const secret of [LAUNCH, SESSION]) {
      expect(document.documentElement.outerHTML).not.toContain(secret);
      expect(window.location.href).not.toContain(secret);
    }
    expect(window.localStorage.length + window.sessionStorage.length).toBe(0);
    expect(document.cookie).toBe('');
    expect(logged).not.toHaveBeenCalled();
  });

  it('ends when the launch token was spent or ran out, and the page asks for nothing more', async () => {
    const fake = fire({ '/fire/v1/sessions': unauthorised, '/fire/v1/status': () => json(200, STATUS) });
    at('/#launch=' + LAUNCH);
    takeFragment(window);
    expect(await openSession({ fetch: fake.fetch })).toEqual({ kind: 'ended', why: 'refused' });
    expect(maySend()).toBe(false);
    expect(await get('/fire/v1/status', {}, { fetch: fake.fetch })).toEqual({ kind: 'unexpected', status: 0 });
    expect(fake.sent.map((one) => one.path)).toEqual(['/fire/v1/sessions']);
  });

  it('ends at the first 401, after which neither a document, a command nor the stream is asked for', async () => {
    let first = true;
    const fake = fire({
      '/fire/v1/sessions': () => json(201, { session_token: SESSION, expires_in_s: 43_200 }),
      '/fire/v1/status': () => {
        const answer = first ? json(200, STATUS) : unauthorised();
        first = false;
        return answer;
      }
    });
    at('/#launch=' + LAUNCH);
    takeFragment(window);
    await openSession({ fetch: fake.fetch });
    expect((await get('/fire/v1/status', {}, { fetch: fake.fetch })).kind).toBe('document');
    expect((await get('/fire/v1/status', {}, { fetch: fake.fetch })).kind).toBe('refused');
    expect(sessionState()).toEqual({ kind: 'ended', why: 'lost' });
    expect(signed({ accept: 'application/json' })).toEqual({ accept: 'application/json' });
    const before = fake.sent.length;
    await get('/fire/v1/status', {}, { fetch: fake.fetch });
    const declared: WriteDeclared = { body: null, answers: [202], idempotencyKey: null, parameters: [] };
    expect(await write('/fire/v1/kb/sync', declared, {}, null, { fetch: fake.fetch })).toEqual({ kind: 'unexpected', status: 0 });
    const states: string[] = [];
    const reader = openStream({ state: (state) => states.push(state.kind), event: () => undefined }, { fetch: fake.fetch });
    await vi.waitFor(() => expect(states).toContain('unexpected'));
    reader.stop();
    expect(fake.sent.length).toBe(before);
  });

  it('is not there for a page opened without a fragment, whose requests go without one', async () => {
    const fake = fire({ '/fire/v1/status': () => json(200, STATUS) });
    at('/');
    expect(takeFragment(window)).toBe(false);
    expect(await openSession({ fetch: fake.fetch })).toEqual({ kind: 'unsigned' });
    await get('/fire/v1/status', {}, { fetch: fake.fetch });
    expect(fake.sent.map((one) => one.path)).toEqual(['/fire/v1/status']);
    expect(Object.keys(fake.sent[0]?.headers ?? {})).toEqual(['accept']);
  });
});

describe('a command', () => {
  const runs: WriteDeclared = {
    body: 'RunRequest',
    answers: [200, 202],
    idempotencyKey: { required: true, pattern: '^[A-Za-z0-9_-]{16,64}$' },
    parameters: []
  };
  const cancel: WriteDeclared = { body: null, answers: [200], idempotencyKey: null, parameters: [{ name: 'run_id', pattern: '^run_[0-9A-HJKMNP-TV-Z]{26}$' }] };
  const RUN = { run_id: 'run_01M7GRTF7HQN2S8PFBCACN05YB', state: 'PROBE' };

  it('is sent with its body as JSON, its content type, its idempotency key and the session, and 202 is a document', async () => {
    const fake = fire({
      '/fire/v1/sessions': () => json(201, { session_token: SESSION, expires_in_s: 43_200 }),
      '/fire/v1/runs': () => json(202, RUN)
    });
    at('/#launch=' + LAUNCH);
    takeFragment(window);
    await openSession({ fetch: fake.fetch });
    const key = idempotencyKey();
    const body = { kind: 'setup', intent: 'balanced' };
    expect(await write('/fire/v1/runs', runs, {}, body, { fetch: fake.fetch, idempotencyKey: key })).toEqual({ kind: 'document', document: RUN });
    const sent = fake.sent[1];
    expect(sent?.method).toBe('POST');
    expect(sent?.body).toBe('{"kind":"setup","intent":"balanced"}');
    expect(sent?.headers).toEqual({
      accept: 'application/json',
      'content-type': 'application/json',
      'idempotency-key': key,
      authorization: `Bearer ${SESSION}`
    });
  });

  it('is not sent without the key a route needs, with a body a route does not take, or with a parameter the server would refuse', async () => {
    const fake = fire({ '/fire/v1/runs': () => json(202, RUN) });
    expect(await write('/fire/v1/runs', runs, {}, { intent: 'balanced' }, { fetch: fake.fetch })).toEqual({ kind: 'unexpected', status: 0 });
    expect(await write('/fire/v1/runs', runs, {}, { intent: 'balanced' }, { fetch: fake.fetch, idempotencyKey: 'short' })).toEqual({ kind: 'unexpected', status: 0 });
    expect(await write('/fire/v1/runs/{run_id}/cancel', cancel, { run_id: RUN.run_id }, { now: true }, { fetch: fake.fetch })).toEqual({
      kind: 'unexpected',
      status: 0
    });
    expect(await write('/fire/v1/runs/{run_id}/cancel', cancel, { run_id: '../admin.token' }, null, { fetch: fake.fetch })).toEqual({
      kind: 'unexpected',
      status: 0
    });
    expect(fake.sent).toEqual([]);
  });

  it('classifies a refusal as a GET does, with its code and reason', async () => {
    const fake = fire({
      '/fire/v1/runs/run_01M7GRTF7HQN2S8PFBCACN05YB/cancel': () =>
        json(409, { error: { code: 'conflict', exit_code: 47, reason: 'RUN_NOT_IN_STATE', message: 'The run is not in a state that takes this.' } })
    });
    const outcome = await write('/fire/v1/runs/{run_id}/cancel', cancel, { run_id: RUN.run_id }, null, { fetch: fake.fetch });
    expect(outcome).toEqual({
      kind: 'refused',
      refusal: {
        by: 'fire',
        status: 409,
        code: 'conflict',
        reason: 'RUN_NOT_IN_STATE',
        message: 'The run is not in a state that takes this.',
        exitCode: 47,
        holder: null,
        holderPid: null
      }
    });
    expect(fake.sent[0]?.headers).toEqual({ accept: 'application/json' });
  });

  it('has an idempotency key of the shape the server takes, new each time', () => {
    const keys = new Set(Array.from({ length: 50 }, () => idempotencyKey()));
    expect(keys.size).toBe(50);
    for (const key of keys) expect(key).toMatch(/^[A-Za-z0-9_-]{32}$/);
    expect(idempotencyKey((bytes) => bytes.fill(0))).toBe('A'.repeat(32));
  });
});
