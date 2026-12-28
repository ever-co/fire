// SPDX-License-Identifier: Apache-2.0
// The development forwarder, against a stand-in for Fire that records what it receives (spec
// F13, A-F13-8). Real sockets on the loopback address, on ports the operating system chose.

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, request, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { connect, type AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

import { isForwarderDocument } from '../src/shared/api/forwarder-document.ts';
import { createForwarder, isWriting, MAX_BODY_BYTES, portFrom, UPSTREAM_ADDRESS, type ForwarderSettings } from './forwarder.ts';

// Made for these tests and for nothing else: the right shapes, and no value any Fire ever issued.
const ADMIN = `fire_adm_${'a'.repeat(64)}`;
const LAUNCH = `fire_lch_${'b'.repeat(64)}`;
const session = (n: number): string => `fire_ses_${String(n).padStart(64, '0')}`;

interface Received {
  method: string;
  url: string;
  headers: Record<string, string | string[] | undefined>;
  raw: string[];
  body: string;
}

interface Answer {
  status: number;
  headers: Record<string, string | number>;
  body: Buffer;
}

interface StandIn {
  port: number;
  received: Received[];
  /** How many sessions were opened. */
  sessions: number;
  /** Sessions numbered below this are no longer known, as after Fire was started again. */
  validFrom: number;
  /** Set to refuse every resource request, whatever it carries. */
  refuseAll: boolean;
  /** Set to refuse the launch-token route. */
  refuseLaunch: boolean;
  /** Held open after the first frame, to stand for a stream. */
  streamClosed: Promise<void>;
}

const closing: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const close of closing.splice(0)) await close();
});

function listen(server: Server): Promise<number> {
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve((server.address() as AddressInfo).port));
  });
}

function shut(server: Server): Promise<void> {
  return new Promise((resolve) => {
    server.closeAllConnections();
    server.close(() => resolve());
  });
}

/** A stand-in for Fire: its two token routes, a document, and a stream. */
async function standIn(): Promise<StandIn> {
  let streamEnded: () => void = () => undefined;
  const state: StandIn = {
    port: 0,
    received: [],
    sessions: 0,
    validFrom: 1,
    refuseAll: false,
    refuseLaunch: false,
    streamClosed: new Promise((resolve) => {
      streamEnded = resolve;
    })
  };
  const server = createServer((incoming, response) => {
    const chunks: Buffer[] = [];
    incoming.on('data', (chunk: Buffer) => chunks.push(chunk));
    incoming.on('end', () => answerIt(incoming, response, Buffer.concat(chunks).toString('utf8')));
  });
  const answerIt = (incoming: IncomingMessage, response: ServerResponse, body: string): void => {
    state.received.push({
      method: incoming.method ?? '',
      url: incoming.url ?? '',
      headers: incoming.headers,
      raw: incoming.rawHeaders,
      body
    });
    const bearer = incoming.headers.authorization;
    const send = (status: number, body: unknown): void => {
      response.writeHead(status, {
        'content-type': 'application/json; charset=utf-8',
        'cache-control': 'no-store',
        'x-content-type-options': 'nosniff',
        'x-not-passed-on': 'secret'
      });
      response.end(JSON.stringify(body));
    };
    if (incoming.url === '/fire/v1/launch-tokens' && incoming.method === 'POST') {
      if (state.refuseLaunch || bearer !== `Bearer ${ADMIN}`) {
        send(401, { error: { code: 'unauthorised', exit_code: 41, message: 'this request is not authorised' } });
        return;
      }
      send(201, { launch_token: LAUNCH, expires_in_s: 60 });
      return;
    }
    if (incoming.url === '/fire/v1/sessions' && incoming.method === 'POST') {
      if (bearer !== `Bearer ${LAUNCH}`) {
        send(401, { error: { code: 'unauthorised', exit_code: 41, message: 'this request is not authorised' } });
        return;
      }
      state.sessions += 1;
      send(201, { session_token: session(state.sessions), expires_in_s: 43_200 });
      return;
    }
    const known = state.sessions >= state.validFrom && bearer === `Bearer ${session(state.sessions)}`;
    if (!known || state.refuseAll) {
      send(401, { error: { code: 'unauthorised', exit_code: 41, message: 'this request is not authorised' } });
      return;
    }
    if (incoming.url === '/fire/v1/events') {
      response.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' });
      response.write('event: hello\ndata: {"api_version":"v1","heartbeat_s":15,"lifetime_s":900}\n\n');
      incoming.socket.on('close', () => streamEnded());
      return;
    }
    send(incoming.method === 'POST' ? 202 : 200, { asked: incoming.url });
  };
  state.port = await listen(server);
  closing.push(() => shut(server));
  return state;
}

/** A folder that stands for a state root, with an admin token in it. */
function stateRoot(token: string | null = ADMIN): string {
  const folder = mkdtempSync(join(tmpdir(), 'ever-fire-web-'));
  if (token !== null) writeFileSync(join(folder, 'admin.token'), `${token}\n`);
  closing.push(() => {
    rmSync(folder, { recursive: true, force: true });
    return Promise.resolve();
  });
  return folder;
}

/** The forwarder on a server of its own, as the development server mounts it. */
async function forwarderOn(apiPort: number, stateDir: string | undefined, writes?: ForwarderSettings['writes']): Promise<number> {
  const handler = createForwarder({ stateDir, apiPort, ...(writes === undefined ? {} : { writes }) });
  const server = createServer((incoming, response) =>
    handler(incoming, response, () => {
      response.writeHead(404, { 'content-type': 'text/plain' });
      response.end("the development server's own");
    })
  );
  const port = await listen(server);
  closing.push(() => shut(server));
  return port;
}

interface Got {
  status: number;
  headers: IncomingMessage['headers'];
  text: string;
  document: unknown;
}

function ask(port: number, path: string, headers: Record<string, string | string[]> = {}, method = 'GET', body?: string): Promise<Got> {
  return new Promise((resolve, reject) => {
    const outgoing = request({
      host: '127.0.0.1',
      port,
      method,
      path,
      agent: false,
      setHost: false,
      headers: { host: `127.0.0.1:${String(port)}`, ...headers }
    });
    outgoing.on('error', reject);
    outgoing.on('response', (incoming) => {
      const chunks: Buffer[] = [];
      incoming.on('data', (chunk: Buffer) => chunks.push(chunk));
      incoming.on('end', () => {
        const text = Buffer.concat(chunks).toString('utf8');
        let document: unknown;
        try {
          document = JSON.parse(text);
        } catch {
          document = undefined;
        }
        resolve({ status: incoming.statusCode ?? 0, headers: incoming.headers, text, document });
      });
    });
    outgoing.end(body);
  });
}

const reasonOf = (got: Got): string | undefined =>
  isForwarderDocument(got.document) ? got.document.forwarder.reason : undefined;

const answerOf = (got: Got): Answer => ({ status: got.status, headers: {}, body: Buffer.from(got.text) });

describe('what the forwarder sends to Fire', () => {
  it("carries Fire's own Host, a session, and nothing of the browser's request", async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const got = await ask(port, '/fire/v1/status', {
      origin: `http://127.0.0.1:${String(port)}`,
      referer: `http://127.0.0.1:${String(port)}/`,
      cookie: 'something=1',
      'sec-fetch-site': 'same-origin',
      'sec-fetch-mode': 'cors',
      'user-agent': 'a browser',
      accept: 'application/json'
    });
    expect(got.status).toBe(200);
    expect(got.document).toEqual({ asked: '/fire/v1/status' });

    const forwarded = fire.received.at(-1);
    expect(forwarded?.headers.host).toBe(`${UPSTREAM_ADDRESS}:${String(fire.port)}`);
    expect(forwarded?.headers.authorization).toBe(`Bearer ${session(1)}`);
    expect(forwarded?.headers.accept).toBe('application/json');
    // Exactly four headers go to Fire. No Origin, no Referer, no cookie, no fetch metadata.
    const names = (forwarded?.raw ?? []).filter((_value, index) => index % 2 === 0).map((name) => name.toLowerCase());
    expect(names.sort()).toEqual(['accept', 'authorization', 'connection', 'host']);
  });

  it('presents the admin token to the launch-token route only, and never to a resource', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    await ask(port, '/fire/v1/status');
    await ask(port, '/fire/v1/machine');
    const withAdmin = fire.received.filter((one) => one.headers.authorization === `Bearer ${ADMIN}`);
    expect(withAdmin.map((one) => `${one.method} ${one.url}`)).toEqual(['POST /fire/v1/launch-tokens']);
    const withLaunch = fire.received.filter((one) => one.headers.authorization === `Bearer ${LAUNCH}`);
    expect(withLaunch.map((one) => `${one.method} ${one.url}`)).toEqual(['POST /fire/v1/sessions']);
    for (const one of fire.received.filter((received) => received.method === 'POST')) {
      expect(one.headers['content-length'] ?? '0').toBe('0');
      expect(one.headers.origin).toBeUndefined();
    }
  });

  it('opens one session however many requests arrive at once', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const all = await Promise.all(Array.from({ length: 8 }, (_unused, n) => ask(port, `/fire/v1/runs?n=${String(n)}`)));
    expect(all.map((got) => got.status)).toEqual(Array.from({ length: 8 }, () => 200));
    expect(fire.sessions).toBe(1);
  });

  it('passes the address on as it came, query and all, for Fire to judge', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    await ask(port, '/fire/v1/status?token=not-a-token');
    expect(fire.received.at(-1)?.url).toBe('/fire/v1/status?token=not-a-token');
  });

  it('opens one new session and repeats once when Fire no longer knows the session', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    expect((await ask(port, '/fire/v1/status')).status).toBe(200);
    fire.validFrom = 2;
    const again = await ask(port, '/fire/v1/status');
    expect(again.status).toBe(200);
    expect(fire.sessions).toBe(2);
    expect(fire.received.at(-1)?.headers.authorization).toBe(`Bearer ${session(2)}`);
  });

  it("passes Fire's refusal on when a second try is refused too", async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    expect((await ask(port, '/fire/v1/status')).status).toBe(200);
    fire.refuseAll = true;
    const refused = await ask(port, '/fire/v1/status');
    expect(refused.status).toBe(401);
    expect(refused.document).toEqual({ error: { code: 'unauthorised', exit_code: 41, message: 'this request is not authorised' } });
    // One new session was opened for the second try, and no more.
    expect(fire.sessions).toBe(2);
  });
});

describe('what the forwarder passes back', () => {
  it("is Fire's status and body, with the headers of the list and no other", async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const got = await ask(port, '/fire/v1/status');
    expect(got.headers['content-type']).toBe('application/json; charset=utf-8');
    expect(got.headers['cache-control']).toBe('no-store');
    expect(got.headers['x-content-type-options']).toBe('nosniff');
    expect(got.headers['x-not-passed-on']).toBeUndefined();
  });

  it('is the stream, as it arrives, and ends the request to Fire when the page goes away', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const first = await new Promise<{ text: string; type: string | undefined; end: () => void }>((resolve, reject) => {
      const outgoing = request({
        host: '127.0.0.1',
        port,
        path: '/fire/v1/events',
        agent: false,
        setHost: false,
        headers: { host: `127.0.0.1:${String(port)}`, accept: 'text/event-stream' }
      });
      outgoing.on('error', reject);
      outgoing.on('response', (incoming) => {
        incoming.once('data', (chunk: Buffer) =>
          resolve({ text: chunk.toString('utf8'), type: incoming.headers['content-type'], end: () => outgoing.destroy() })
        );
      });
      outgoing.end();
    });
    // The first frame arrived while the stream was still open: nothing was buffered to its end.
    expect(first.type).toBe('text/event-stream');
    expect(first.text).toBe('event: hello\ndata: {"api_version":"v1","heartbeat_s":15,"lifetime_s":900}\n\n');
    expect(fire.received.at(-1)?.headers.accept).toBe('text/event-stream');
    first.end();
    await fire.streamClosed;
  });
});

describe('what the forwarder refuses itself', () => {
  async function refusedWithNothingSent(
    headers: Record<string, string | string[]>,
    method = 'GET'
  ): Promise<{ got: Got; sent: number }> {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const resolved = Object.fromEntries(
      Object.entries(headers).map(([name, value]) => [
        name,
        typeof value === 'string' ? value.replace('<port>', String(port)) : value.map((one) => one.replace('<port>', String(port)))
      ])
    );
    const got = await ask(port, '/fire/v1/status', resolved, method);
    return { got, sent: fire.received.length };
  }

  it.each([
    ['another name', { host: 'attacker.example' }],
    ['another name on the right port', { host: 'attacker.example:<port>' }],
    ['the loopback address without a port', { host: '127.0.0.1' }],
    ['another port', { host: '127.0.0.1:1' }],
    ['a trailing dot', { host: 'localhost.:<port>' }]
  ])('a Host that is not its own: %s', async (_name, headers) => {
    const { got, sent } = await refusedWithNothingSent(headers);
    expect(got.status).toBe(403);
    expect(reasonOf(got)).toBe('HOST_NOT_ALLOWED');
    expect(sent).toBe(0);
  });

  it('two Host headers, each of them its own', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const own = `127.0.0.1:${String(port)}`;
    // Written by hand: a client library will not send the same header twice.
    const answer = await new Promise<string>((resolve, reject) => {
      const socket = connect(port, '127.0.0.1', () => {
        socket.write(['GET /fire/v1/status HTTP/1.1', `Host: ${own}`, `Host: ${own}`, 'Connection: close', '', ''].join('\r\n'));
      });
      const chunks: Buffer[] = [];
      socket.on('data', (chunk: Buffer) => chunks.push(chunk));
      socket.on('error', reject);
      socket.on('close', () => resolve(Buffer.concat(chunks).toString('utf8')));
    });
    expect(answer.startsWith('HTTP/1.1 403 ')).toBe(true);
    expect(answer).toContain('"reason":"HOST_NOT_ALLOWED"');
    expect(fire.received).toEqual([]);
  });

  it.each([
    ['its own address', { host: '127.0.0.1:<port>' }],
    ['localhost', { host: 'localhost:<port>' }],
    ['localhost in capitals', { host: 'LOCALHOST:<port>' }],
    ['its own origin', { origin: 'http://127.0.0.1:<port>' }],
    ['its own origin by name', { host: 'localhost:<port>', origin: 'http://localhost:<port>' }],
    ['a same-origin request', { 'sec-fetch-site': 'same-origin' }],
    ['a request the user typed', { 'sec-fetch-site': 'none' }]
  ])('and serves %s', async (_name, headers) => {
    const { got } = await refusedWithNothingSent(headers);
    expect(got.status).toBe(200);
  });

  it.each([
    ['another site', { origin: 'http://attacker.example' }],
    ['no origin at all', { origin: 'null' }],
    ['the right host on another port', { origin: 'http://127.0.0.1:1' }],
    ['https instead of http', { origin: 'https://127.0.0.1:<port>' }],
    ['a cross-site request', { 'sec-fetch-site': 'cross-site' }],
    ['a same-site request', { 'sec-fetch-site': 'same-site' }]
  ])('a request from a page that is not its own: %s', async (_name, headers) => {
    const { got, sent } = await refusedWithNothingSent(headers);
    expect(got.status).toBe(403);
    expect(reasonOf(got)).toBe('ORIGIN_NOT_ALLOWED');
    expect(sent).toBe(0);
  });

  it.each(['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS', 'HEAD'])('a %s', async (method) => {
    const { got, sent } = await refusedWithNothingSent({}, method);
    expect(got.status).toBe(405);
    if (method !== 'HEAD') expect(reasonOf(got)).toBe('METHOD_NOT_ALLOWED');
    expect(sent).toBe(0);
  });

  it('checks the Host before the method, as Fire does', async () => {
    const { got } = await refusedWithNothingSent({ host: 'attacker.example' }, 'POST');
    expect(reasonOf(got)).toBe('HOST_NOT_ALLOWED');
  });

  it('never grants another origin anything, on a refusal or on an answer', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const answers = [
      await ask(port, '/fire/v1/status'),
      await ask(port, '/fire/v1/status', { origin: 'http://attacker.example' }),
      await ask(port, '/fire/v1/status', {}, 'OPTIONS')
    ];
    for (const got of answers) {
      expect(Object.keys(got.headers).filter((name) => name.startsWith('access-control-'))).toEqual([]);
    }
  });

  it('leaves everything outside /fire/v1 to the development server', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const got = await ask(port, '/src/main.tsx');
    expect(got.status).toBe(404);
    expect(got.text).toBe("the development server's own");
    expect(fire.received).toEqual([]);
  });
});

describe('when Fire cannot be reached', () => {
  it("answers with its own document, never one dressed as Fire's", async () => {
    // A port nothing listens on: taken from the operating system, then given back.
    const server = createServer();
    const free = await listen(server);
    await shut(server);
    const port = await forwarderOn(free, stateRoot());
    const got = await ask(port, '/fire/v1/status');
    expect(got.status).toBe(502);
    expect(reasonOf(got)).toBe('SERVER_NOT_REACHABLE');
    expect(got.document).not.toHaveProperty('error');
  });

  it('says so when no state root is named', async () => {
    const fire = await standIn();
    const got = await ask(await forwarderOn(fire.port, undefined), '/fire/v1/status');
    expect(got.status).toBe(502);
    expect(reasonOf(got)).toBe('STATE_ROOT_NOT_NAMED');
    expect(fire.received).toEqual([]);
  });

  it('says so when the state root holds no token, or something that is not one, and sends nothing', async () => {
    const fire = await standIn();
    for (const token of [null, 'not a token', `fire_ses_${'c'.repeat(64)}`, `${ADMIN}0`]) {
      const got = await ask(await forwarderOn(fire.port, stateRoot(token)), '/fire/v1/status');
      expect(got.status).toBe(502);
      expect(reasonOf(got)).toBe('TOKEN_NOT_READABLE');
    }
    expect(fire.received).toEqual([]);
  });

  it('says so when Fire will not open a session, and tries again on the next request', async () => {
    const fire = await standIn();
    fire.refuseLaunch = true;
    const port = await forwarderOn(fire.port, stateRoot());
    const refused = await ask(port, '/fire/v1/status');
    expect(refused.status).toBe(502);
    expect(reasonOf(refused)).toBe('SESSION_REFUSED');
    fire.refuseLaunch = false;
    expect((await ask(port, '/fire/v1/status')).status).toBe(200);
  });

  it('reads the token again for each session, so a state root made anew is picked up', async () => {
    const fire = await standIn();
    const root = stateRoot(null);
    const port = await forwarderOn(fire.port, root);
    expect(reasonOf(await ask(port, '/fire/v1/status'))).toBe('TOKEN_NOT_READABLE');
    writeFileSync(join(root, 'admin.token'), ADMIN);
    expect((await ask(port, '/fire/v1/status')).status).toBe(200);
  });
});

describe('what the forwarder says', () => {
  it('never holds a token, whatever was asked and however it ended', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot());
    const answers: Answer[] = [];
    for (const [path, headers, method] of [
      ['/fire/v1/status', {}, 'GET'],
      [`/fire/v1/status?token=${ADMIN}`, {}, 'GET'],
      ['/fire/v1/status', { origin: 'http://attacker.example' }, 'GET'],
      ['/fire/v1/status', { host: 'attacker.example' }, 'GET'],
      ['/fire/v1/launch-tokens', {}, 'POST'],
      ['/fire/v1/sessions', {}, 'POST']
    ] as const) {
      answers.push(answerOf(await ask(port, path, headers, method)));
    }
    fire.validFrom = 2;
    fire.refuseLaunch = true;
    answers.push(answerOf(await ask(port, '/fire/v1/status')));
    for (const answer of answers) {
      // The one address above that held a token is echoed back by the stand-in, not the forwarder.
      const text = answer.body.toString('utf8').replace(`?token=${ADMIN}`, '');
      expect(/fire_(adm|lch|ses)_/.test(text), text).toBe(false);
    }
  });

  it('cannot be made to mint a token for a page: neither token route is passed on, whatever the method', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot(), WRITES);
    const origin = { origin: `http://127.0.0.1:${String(port)}` };
    for (const path of ['/fire/v1/launch-tokens', '/fire/v1/sessions']) {
      for (const method of ['GET', 'POST']) {
        const got = await ask(port, path, method === 'POST' ? origin : {}, method);
        expect(got.status, `${method} ${path}`).toBe(403);
        expect(reasonOf(got)).toBe('ROUTE_NOT_FORWARDED');
      }
    }
    expect(fire.received).toEqual([]);
  });
});

/** Writing routes as the generated table gives them, for a contract that has them. */
const WRITES: NonNullable<ForwarderSettings['writes']> = {
  '/fire/v1/runs': { parameters: [] },
  '/fire/v1/kb/sync': { parameters: [] },
  '/fire/v1/runs/{run_id}/cancel': { parameters: [{ name: 'run_id', pattern: '^run_[0-9A-HJKMNP-TV-Z]{26}$' }] }
};
const RUN_ID = 'run_01M7GRTF7HQN2S8PFBCACN05YB';

describe('a command the page sends (D-F13-31, A-F13-22)', () => {
  it('is passed on to a writing route with its body, its type and its idempotency key, and nothing else of the browser', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot(), WRITES);
    const body = '{"kind":"setup","intent":"balanced"}';
    const got = await ask(
      port,
      '/fire/v1/runs',
      {
        origin: `http://127.0.0.1:${String(port)}`,
        'sec-fetch-site': 'same-origin',
        'content-type': 'application/json',
        'content-length': String(Buffer.byteLength(body)),
        'idempotency-key': 'k3yK3yK3yK3yK3yK3yK3yK3yK3yK3yK3',
        cookie: 'something=1',
        referer: `http://127.0.0.1:${String(port)}/`
      },
      'POST',
      body
    );
    expect(got.status).toBe(202);
    const forwarded = fire.received.at(-1);
    expect(forwarded?.method).toBe('POST');
    expect(forwarded?.url).toBe('/fire/v1/runs');
    expect(forwarded?.body).toBe(body);
    expect(forwarded?.headers['content-type']).toBe('application/json');
    expect(forwarded?.headers['idempotency-key']).toBe('k3yK3yK3yK3yK3yK3yK3yK3yK3yK3yK3');
    expect(forwarded?.headers['content-length']).toBe(String(Buffer.byteLength(body)));
    expect(forwarded?.headers.authorization).toBe(`Bearer ${session(1)}`);
    const names = (forwarded?.raw ?? []).filter((_value, index) => index % 2 === 0).map((name) => name.toLowerCase());
    expect(names.sort()).toEqual(['accept', 'authorization', 'connection', 'content-length', 'content-type', 'host', 'idempotency-key']);
  });

  it('is passed on with no body where the route takes none, and to a route with a run id', async () => {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot(), WRITES);
    const origin = { origin: `http://127.0.0.1:${String(port)}`, 'content-length': '0' };
    expect((await ask(port, '/fire/v1/kb/sync', origin, 'POST')).status).toBe(202);
    expect((await ask(port, `/fire/v1/runs/${RUN_ID}/cancel`, origin, 'POST')).status).toBe(202);
    const posts = fire.received.filter((one) => one.method === 'POST' && one.url.startsWith('/fire/v1/') && !one.url.endsWith('tokens') && !one.url.endsWith('sessions'));
    expect(posts.map((one) => [one.url, one.body, one.headers['content-length']])).toEqual([
      ['/fire/v1/kb/sync', '', '0'],
      [`/fire/v1/runs/${RUN_ID}/cancel`, '', '0']
    ]);
  });

  async function refused(path: string, headers: Record<string, string>, body?: string): Promise<{ got: Got; sent: number }> {
    const fire = await standIn();
    const port = await forwarderOn(fire.port, stateRoot(), WRITES);
    const resolved = Object.fromEntries(Object.entries(headers).map(([name, value]) => [name, value.replace('<port>', String(port))]));
    const got = await ask(port, path, resolved, 'POST', body);
    return { got, sent: fire.received.length };
  }

  it.each([
    ['without an Origin', '/fire/v1/runs', { 'content-length': '2' }, 403, 'ORIGIN_NOT_ALLOWED'],
    ['from a foreign Origin', '/fire/v1/runs', { origin: 'http://attacker.example', 'content-length': '2' }, 403, 'ORIGIN_NOT_ALLOWED'],
    ['from another site', '/fire/v1/runs', { origin: 'http://127.0.0.1:<port>', 'sec-fetch-site': 'cross-site', 'content-length': '2' }, 403, 'ORIGIN_NOT_ALLOWED'],
    ['above 16 KiB', '/fire/v1/runs', { origin: 'http://127.0.0.1:<port>', 'content-length': String(MAX_BODY_BYTES + 1) }, 413, 'BODY_TOO_LARGE'],
    ['in pieces of no stated length', '/fire/v1/runs', { origin: 'http://127.0.0.1:<port>', 'transfer-encoding': 'chunked' }, 413, 'BODY_TOO_LARGE'],
    ['to a route that does not write', '/fire/v1/status', { origin: 'http://127.0.0.1:<port>', 'content-length': '2' }, 405, 'METHOD_NOT_ALLOWED'],
    ['to a writing route with a query', '/fire/v1/runs?x=1', { origin: 'http://127.0.0.1:<port>', 'content-length': '2' }, 405, 'METHOD_NOT_ALLOWED'],
    ['to a run that is not a run id', '/fire/v1/runs/run_x/cancel', { origin: 'http://127.0.0.1:<port>', 'content-length': '2' }, 405, 'METHOD_NOT_ALLOWED'],
    ['to a token route', '/fire/v1/sessions', { origin: 'http://127.0.0.1:<port>', 'content-length': '2' }, 403, 'ROUTE_NOT_FORWARDED']
  ])('is refused %s, and nothing is sent to Fire', async (_name, path, headers, status, reason) => {
    const named: Record<string, string> = headers;
    const { got, sent } = await refused(path, named, named['content-length'] === '2' || named['transfer-encoding'] !== undefined ? '{}' : undefined);
    expect(got.status).toBe(status);
    expect(reasonOf(got)).toBe(reason);
    expect(sent).toBe(0);
  });

  it('knows a writing route by its path and its parameters only', () => {
    expect(isWriting('/fire/v1/runs', WRITES)).toBe(true);
    expect(isWriting(`/fire/v1/runs/${RUN_ID}/cancel`, WRITES)).toBe(true);
    for (const url of ['/fire/v1/runs/', '/fire/v1/runs?x', `/fire/v1/runs/${RUN_ID}/cancel/x`, '/fire/v1/runs/../kb/sync', `/fire/v1/runs/${RUN_ID.toLowerCase()}/cancel`]) {
      expect(isWriting(url, WRITES), url).toBe(false);
    }
  });
});

describe('a port from the environment', () => {
  it('is the default when none is given, and an error when it is not a port', () => {
    expect(portFrom(undefined, 3473, 'X')).toBe(3473);
    expect(portFrom('', 3473, 'X')).toBe(3473);
    expect(portFrom('34731', 3473, 'X')).toBe(34731);
    for (const bad of ['0', '70000', 'abc', '80.5', '127.0.0.1:80']) {
      expect(() => portFrom(bad, 3473, 'FIRE_WEB_API_PORT')).toThrow(/FIRE_WEB_API_PORT/);
    }
  });
});
