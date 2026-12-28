// SPDX-License-Identifier: Apache-2.0
// One `GET`, four outcomes, each from an answer that was really given (spec F13, A-F13-5).

import { describe, expect, it } from 'vitest';

import { document, exchange, replay, response } from '../../test/recordings';
import { address, classify, get, queryOf, requestInit, type Fetch, type QueryParameter } from './client';
import type { KbStatus, Status } from './fire-v1.gen';

describe('an address', () => {
  it('is a route of the contract, with a run id only when it is one', () => {
    expect(address('/fire/v1/status')).toBe('/fire/v1/status');
    expect(address('/fire/v1/runs/{run_id}/plan', { run_id: 'run_01M7BDSCJ41F684NGHDNV4MW85' })).toBe(
      '/fire/v1/runs/run_01M7BDSCJ41F684NGHDNV4MW85/plan'
    );
  });

  it('is not made from anything that is not a run id', () => {
    for (const bad of ['', 'run_x', '../admin.token', 'run_01M7BDSCJ41F684NGHDNV4MW85?token=x', 'run_01m7bdscj41f684nghdnv4mw85']) {
      expect(address('/fire/v1/runs/{run_id}', { run_id: bad })).toBeNull();
    }
    expect(address('/fire/v1/runs/{run_id}')).toBeNull();
  });

  it('asks the judged catalogue with the three values the contract declares, and no other', () => {
    expect(address('/fire/v1/catalog/models', {}, { slot: 'text', intent: 'balanced' })).toBe(
      '/fire/v1/catalog/models?slot=text&intent=balanced'
    );
    expect(address('/fire/v1/catalog/models', {}, { slot: 'text', intent: 'fastest', model: 'kind.some-id' })).toBe(
      '/fire/v1/catalog/models?slot=text&intent=fastest&model=kind.some-id'
    );
    expect(address('/fire/v1/catalog/models', {}, { slot: 'text' })).toBeNull();
    expect(address('/fire/v1/catalog/models', {}, { slot: 'text', intent: 'cleverest' })).toBeNull();
    expect(address('/fire/v1/catalog/models', {}, { slot: 'text', intent: 'balanced', token: 'x' })).toBeNull();
    expect(address('/fire/v1/catalog/models', {}, { slot: 'text', intent: 'balanced', model: 'a/../b' })).toBeNull();
  });

  it('takes no query on a route that declares none, whatever it is called', () => {
    expect(address('/fire/v1/status', {}, {})).toBe('/fire/v1/status');
    for (const name of ['token', 'access_token', 'key', 'verbose']) {
      expect(address('/fire/v1/status', {}, { [name]: 'x' })).toBeNull();
    }
  });

  it('takes a query only of the parameters a route declares, each value one the contract allows', () => {
    // The shape the generated table gives a route's query; no route of today's contract has one.
    const declared: QueryParameter[] = [
      { name: 'slot', required: true, words: ['text', 'embeddings'], pattern: null },
      { name: 'intent', required: true, words: ['fastest', 'balanced'], pattern: null },
      { name: 'model', required: false, words: null, pattern: '^[A-Za-z0-9._-]{1,128}$' }
    ];
    expect(queryOf(declared, { slot: 'text', intent: 'balanced' })).toBe('?slot=text&intent=balanced');
    expect(queryOf(declared, { intent: 'fastest', model: 'kind.some-id', slot: 'embeddings' })).toBe(
      '?slot=embeddings&intent=fastest&model=kind.some-id'
    );
    expect(queryOf(declared, { slot: 'text', intent: 'balanced', model: undefined })).toBe('?slot=text&intent=balanced');
    // A needed value that is missing, a word outside the vocabulary, a value outside the pattern,
    // and a name that was never declared: each means no address at all.
    expect(queryOf(declared, { slot: 'text' })).toBeNull();
    expect(queryOf(declared, { slot: 'text', intent: 'cleverest' })).toBeNull();
    expect(queryOf(declared, { slot: 'text', intent: 'balanced', model: 'a b&token=x' })).toBeNull();
    expect(queryOf(declared, { slot: 'text', intent: 'balanced', token: 'x' })).toBeNull();
    expect(queryOf([], {})).toBe('');
  });

  it('that cannot be made is not requested', async () => {
    const seen: string[] = [];
    const outcome = await get('/fire/v1/runs/{run_id}', { run_id: 'nothing' }, { fetch: replay('edge-planned', seen) });
    expect(outcome).toEqual({ kind: 'unexpected', status: 0 });
    expect(seen).toEqual([]);
  });
});

describe('a request', () => {
  it('is a GET that carries no credential, follows no redirect and keeps nothing', () => {
    const init = requestInit('application/json', undefined);
    expect(init).toEqual({
      method: 'GET',
      headers: { accept: 'application/json' },
      credentials: 'omit',
      redirect: 'error',
      cache: 'no-store',
      referrerPolicy: 'no-referrer'
    });
  });

  it('goes to the route and nowhere else', async () => {
    const seen: string[] = [];
    await get('/fire/v1/status', {}, { fetch: replay('edge-synced', seen) });
    expect(seen).toEqual(['/fire/v1/status']);
  });
});

describe('an outcome', () => {
  it('is the document, when Fire served one', async () => {
    const outcome = await get('/fire/v1/status', {}, { fetch: replay('edge-synced') });
    expect(outcome).toEqual({ kind: 'document', document: document<Status>('edge-synced', 'status') });
    const kb = await get('/fire/v1/kb', {}, { fetch: replay('edge-synced') });
    expect(kb.kind === 'document' && kb.document.release).toBe(document<KbStatus>('edge-synced', 'kb').release);
  });

  it("is Fire's refusal, in Fire's own words, when nothing is synced", async () => {
    const outcome = await get('/fire/v1/kb', {}, { fetch: replay('edge-empty') });
    expect(outcome).toEqual({
      kind: 'refused',
      refusal: {
        by: 'fire',
        status: 409,
        code: 'kb_not_synced',
        reason: null,
        message: 'no knowledge base has been synced yet: run `fire kb sync`',
        exitCode: 20,
        holder: null,
        holderPid: null
      }
    });
  });

  it("carries the reason of a refusal that has one, as with a credential in an address", () => {
    const recorded = exchange('edge-empty', 'credential-in-address');
    const outcome = classify(recorded.status, document('edge-empty', 'credential-in-address'));
    expect(outcome.kind === 'refused' && outcome.refusal).toMatchObject({
      by: 'fire',
      status: 400,
      code: 'bad_request',
      reason: 'CREDENTIAL_IN_URL'
    });
  });

  it("is the forwarder's refusal when the forwarder refused, and is not taken for Fire's", () => {
    for (const [name, reason, status] of [
      ['forwarder-other-port', 'HOST_NOT_ALLOWED', 403],
      ['forwarder-foreign-origin', 'ORIGIN_NOT_ALLOWED', 403],
      ['forwarder-cross-site', 'ORIGIN_NOT_ALLOWED', 403],
      ['forwarder-post', 'METHOD_NOT_ALLOWED', 405]
    ] as const) {
      const outcome = classify(exchange('edge-empty', name).status, document('edge-empty', name));
      expect(outcome.kind === 'refused' && outcome.refusal, name).toMatchObject({ by: 'forwarder', code: null, reason, status });
    }
  });

  it('is unreachable, said by the forwarder, when Fire is stopped', async () => {
    const outcome = await get('/fire/v1/status', {}, { fetch: replay('edge-stopped') });
    expect(outcome).toEqual({
      kind: 'unreachable',
      saidBy: 'forwarder',
      reason: 'SERVER_NOT_REACHABLE',
      message: 'Fire is not answering on this machine. `fire serve` starts it.'
    });
  });

  it('is unreachable, said by the browser, when the request does not complete', async () => {
    const failing: Fetch = () => Promise.reject(new TypeError('Failed to fetch'));
    expect(await get('/fire/v1/status', {}, { fetch: failing })).toEqual({
      kind: 'unreachable',
      saidBy: 'browser',
      reason: null,
      message: null
    });
  });

  it('is unexpected, with the status and nothing of the body, when the answer is not a document', async () => {
    // What the development server itself answers to a foreign host name: text, in its own words.
    const text: Fetch = () => Promise.resolve(response('edge-empty', 'development-server-foreign-host'));
    expect(await get('/fire/v1/status', {}, { fetch: text })).toEqual({ kind: 'unexpected', status: 403 });
    const page: Fetch = () => Promise.resolve(new Response('<!doctype html><title>x</title>', { status: 200 }));
    expect(await get('/fire/v1/status', {}, { fetch: page })).toEqual({ kind: 'unexpected', status: 200 });
    const other: Fetch = () => Promise.resolve(new Response('{"something":"else"}', { status: 500 }));
    expect(await get('/fire/v1/status', {}, { fetch: other })).toEqual({ kind: 'unexpected', status: 500 });
  });

  it("is never a document when the body is the forwarder's, whatever the status", async () => {
    const odd: Fetch = () =>
      Promise.resolve(new Response('{"forwarder":{"reason":"SERVER_NOT_REACHABLE","message":"x"}}', { status: 200 }));
    expect((await get('/fire/v1/status', {}, { fetch: odd })).kind).toBe('unreachable');
  });
});
