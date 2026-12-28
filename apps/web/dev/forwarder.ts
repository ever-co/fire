// SPDX-License-Identifier: Apache-2.0
// The development forwarder (spec F13, D-F13-10, D-F13-11 and, for writing, D-F13-31).
//
// A page served by a development server is, to Fire, a page of another origin, and Fire refuses
// it. This handler lets such a page reach Fire without any of Fire's checks being loosened: for a
// request under `/fire/v1` it opens a request of its own to Fire on the loopback address, with
// Fire's own `Host`, no `Origin`, and a session it opened itself. The browser holds no
// credential.
//
// A server put in front of Fire takes Fire's `Host` and `Origin` checks on itself (spec F12, §3),
// so they are made here, before anything is sent on. A `POST` is passed on only to a route the
// generated table marks as writing, from the development server's own page, with a body of at
// most 16 KiB; the two routes that hand out a token are never passed on (D-F13-31).
//
// This file runs in Node, on a developer's machine. It is never part of the built page.

import { readFile } from 'node:fs/promises';
import { request, type IncomingMessage, type ServerResponse } from 'node:http';
import { join } from 'node:path';

import { writes, type LaunchToken, type Session } from '../src/shared/api/fire-v1.gen.ts';
import { FORWARDER_REASONS, type ForwarderDocument, type ForwarderReason } from '../src/shared/api/forwarder-document.ts';

/** The only address anything is ever forwarded to. A constant: no setting reaches it. */
export const UPSTREAM_ADDRESS = '127.0.0.1';
/** What the forwarder answers for. Everything else is the development server's own. */
const PREFIX = '/fire/v1/';
/** The file F01 keeps the admin token in, inside the state root. */
const TOKEN_FILE = 'admin.token';
/** How long Fire is given to begin an answer. */
const UPSTREAM_DEADLINE_MS = 30_000;
/** The largest body a command may have: Fire's `max_command_bytes` (F12 D-F12-56). */
export const MAX_BODY_BYTES = 16 * 1024;
/** The two routes that hand out a token. A page never asks for either (D-F13-31). */
const TOKEN_ROUTES = ['/fire/v1/launch-tokens', '/fire/v1/sessions'];

/** One fixed sentence per reason. None is built from a request, and none holds a token. */
const MESSAGES: Record<ForwarderReason, string> = {
  METHOD_NOT_ALLOWED: 'The development forwarder sends GET requests, and POST requests to the routes that write only.',
  BODY_TOO_LARGE: 'The development forwarder sends a body of at most 16 KiB, with its length stated.',
  ROUTE_NOT_FORWARDED: 'The development forwarder never passes on a request to the routes that hand out a token.',
  HOST_NOT_ALLOWED: 'The development forwarder answers only requests addressed to its own loopback address and port.',
  ORIGIN_NOT_ALLOWED: 'The development forwarder answers only its own page.',
  STATE_ROOT_NOT_NAMED:
    'The development forwarder does not know which state root to read. Set FIRE_STATE_DIR to the folder `fire state --json` prints as `root`, and start the development server again.',
  TOKEN_NOT_READABLE:
    'The development forwarder could not read the admin token in the state root that FIRE_STATE_DIR names. `fire state init` creates it.',
  SERVER_NOT_REACHABLE: 'Fire is not answering on this machine. `fire serve` starts it.',
  SESSION_REFUSED: 'Fire did not open a session for the development forwarder.'
};

export interface ForwarderSettings {
  /** The state root whose admin token is read. Absent when `FIRE_STATE_DIR` is not set. */
  stateDir: string | undefined;
  /** The port Fire listens on, on the loopback address. */
  apiPort: number;
  /** The writing routes, with the patterns of their path parameters. The generated table unless a test names others. */
  writes?: Readonly<Record<string, { parameters: readonly { name: string; pattern: string }[] }>>;
}

/** Whether an address is a writing route of the table: its path only, each parameter matching its pattern. */
export function isWriting(url: string, table: NonNullable<ForwarderSettings['writes']>): boolean {
  if (url.includes('?') || url.includes('#')) return false;
  const asked = url.split('/');
  return Object.entries(table).some(([route, declared]) => {
    const parts = route.split('/');
    return (
      parts.length === asked.length &&
      parts.every((part, at) => {
        const value = asked[at] ?? '';
        const parameter = declared.parameters.find((one) => part === `{${one.name}}`);
        return parameter === undefined ? part === value : new RegExp(parameter.pattern).test(value);
      })
    );
  });
}

/** A handler in the shape Vite's development and preview servers take. */
export type Forwarder = (request: IncomingMessage, response: ServerResponse, next: () => void) => void;

type Opened = { ok: true; token: string } | { ok: false; reason: ForwarderReason };

/** The headers of Fire's answer that are passed on. Nothing else is, and never an `Access-Control-*`. */
const PASSED_ON = [
  'content-type',
  'content-length',
  'cache-control',
  'x-content-type-options',
  'cross-origin-resource-policy',
  'content-security-policy',
  'referrer-policy',
  'www-authenticate'
];

/** A port from the environment, or the default. Throws on anything that is not a port. */
export function portFrom(value: string | undefined, fallback: number, name: string): number {
  if (value === undefined || value.trim() === '') return fallback;
  const port = Number(value);
  if (!Number.isInteger(port) || port < 1 || port > 65_535) {
    throw new Error(`${name} must be a port between 1 and 65535`);
  }
  return port;
}

/** Every value of one header, as the client sent them: two `Host` lines are two values. */
function values(incoming: IncomingMessage, name: string): string[] {
  const found: string[] = [];
  for (let index = 0; index + 1 < incoming.rawHeaders.length; index += 2) {
    if (incoming.rawHeaders[index]?.toLowerCase() === name) found.push(incoming.rawHeaders[index + 1] ?? '');
  }
  return found;
}

function isLoopback(address: string | undefined): boolean {
  return address === '127.0.0.1' || address === '::1' || address === '::ffff:127.0.0.1';
}

/** `Host` as Fire checks it (D-F12-6), for this server's own port. */
function isOwnHost(host: string, port: number): boolean {
  return host === `127.0.0.1:${port}` || host.toLowerCase() === `localhost:${port}`;
}

/** `Origin` as Fire checks it (D-F12-7), for this server's own port. */
function isOwnOrigin(origin: string, port: number): boolean {
  return origin === `http://127.0.0.1:${port}` || origin === `http://localhost:${port}`;
}

function answer(response: ServerResponse, reason: ForwarderReason): void {
  if (response.headersSent) {
    response.destroy();
    return;
  }
  const document: ForwarderDocument = { forwarder: { reason, message: MESSAGES[reason] } };
  const body = Buffer.from(JSON.stringify(document));
  response.writeHead(FORWARDER_REASONS[reason], {
    'content-type': 'application/json; charset=utf-8',
    'content-length': body.length,
    'cache-control': 'no-store',
    'x-content-type-options': 'nosniff',
    'cross-origin-resource-policy': 'same-origin',
    'referrer-policy': 'no-referrer'
  });
  response.end(body);
}

/** Builds the handler. It keeps one session, in memory, for as long as Fire accepts it. */
export function createForwarder(settings: ForwarderSettings): Forwarder {
  let session: Promise<Opened> | undefined;
  const writing = settings.writes ?? writes;

  /** One bodiless `POST` to Fire with a bearer token; the answer's status and its JSON. */
  function post(path: string, token: string): Promise<{ status: number; document: unknown } | undefined> {
    return new Promise((resolve) => {
      const upstream = request({
        host: UPSTREAM_ADDRESS,
        port: settings.apiPort,
        method: 'POST',
        path,
        agent: false,
        setHost: false,
        headers: {
          host: `${UPSTREAM_ADDRESS}:${settings.apiPort}`,
          authorization: `Bearer ${token}`,
          accept: 'application/json',
          connection: 'close'
        }
      });
      upstream.setTimeout(UPSTREAM_DEADLINE_MS, () => upstream.destroy());
      upstream.on('error', () => resolve(undefined));
      upstream.on('response', (incoming) => {
        const chunks: Buffer[] = [];
        incoming.on('data', (chunk: Buffer) => chunks.push(chunk));
        incoming.on('error', () => resolve(undefined));
        incoming.on('end', () => {
          let document: unknown;
          try {
            document = JSON.parse(Buffer.concat(chunks).toString('utf8'));
          } catch {
            document = undefined;
          }
          resolve({ status: incoming.statusCode ?? 0, document });
        });
      });
      upstream.end();
    });
  }

  /** Reads the admin token, mints a launch token and exchanges it at once (spec F12, D-F12-14, D-F12-15). */
  async function open(): Promise<Opened> {
    if (settings.stateDir === undefined || settings.stateDir.trim() === '') {
      return { ok: false, reason: 'STATE_ROOT_NOT_NAMED' };
    }
    let admin: string;
    try {
      admin = (await readFile(join(settings.stateDir, TOKEN_FILE), 'utf8')).trim();
    } catch {
      return { ok: false, reason: 'TOKEN_NOT_READABLE' };
    }
    // Only something shaped like an admin token is ever sent anywhere.
    if (!/^fire_adm_[0-9a-f]{64}$/.test(admin)) return { ok: false, reason: 'TOKEN_NOT_READABLE' };

    const minted = await post('/fire/v1/launch-tokens', admin);
    if (minted === undefined) return { ok: false, reason: 'SERVER_NOT_REACHABLE' };
    const launch = (minted.document as Partial<LaunchToken> | undefined)?.launch_token;
    if (minted.status !== 201 || typeof launch !== 'string') return { ok: false, reason: 'SESSION_REFUSED' };

    const exchanged = await post('/fire/v1/sessions', launch);
    if (exchanged === undefined) return { ok: false, reason: 'SERVER_NOT_REACHABLE' };
    const token = (exchanged.document as Partial<Session> | undefined)?.session_token;
    if (exchanged.status !== 201 || typeof token !== 'string') return { ok: false, reason: 'SESSION_REFUSED' };
    return { ok: true, token };
  }

  /** The session in use, opening one when there is none. However many ask, one is opened. */
  function current(): Promise<Opened> {
    if (session === undefined) {
      const opening = open();
      session = opening;
      void opening.then((opened) => {
        // A failure is not kept: the next request tries again.
        if (!opened.ok && session === opening) session = undefined;
      });
    }
    return session;
  }

  async function forward(incoming: IncomingMessage, response: ServerResponse, repeated: boolean, body?: Buffer): Promise<void> {
    const mine = current();
    const opened = await mine;
    if (response.destroyed) return;
    if (!opened.ok) {
      answer(response, opened.reason);
      return;
    }
    const accept = values(incoming, 'accept')[0] ?? '*/*';
    // A command carries its body as it came, its type and its idempotency key, and the length
    // the forwarder counted; nothing else of the browser's is copied.
    const command: Record<string, string> = {};
    if (body !== undefined) {
      const type = values(incoming, 'content-type')[0];
      const key = values(incoming, 'idempotency-key');
      if (type !== undefined) command['content-type'] = type;
      if (key.length === 1 && key[0] !== undefined) command['idempotency-key'] = key[0];
      command['content-length'] = String(body.length);
    }
    const upstream = request({
      host: UPSTREAM_ADDRESS,
      port: settings.apiPort,
      method: body === undefined ? 'GET' : 'POST',
      path: incoming.url,
      agent: false,
      setHost: false,
      // Fire's own `Host`, the session, and what the page will take. Nothing of the browser's
      // request is copied: no `Origin`, no `Referer`, no cookie, no fetch metadata.
      headers: {
        host: `${UPSTREAM_ADDRESS}:${settings.apiPort}`,
        authorization: `Bearer ${opened.token}`,
        accept,
        connection: 'close',
        ...command
      }
    });
    const deadline = setTimeout(() => upstream.destroy(), UPSTREAM_DEADLINE_MS);
    // A page that goes away ends its request to Fire, so a closed tab frees its stream.
    response.on('close', () => upstream.destroy());
    upstream.on('error', () => {
      clearTimeout(deadline);
      answer(response, 'SERVER_NOT_REACHABLE');
    });
    upstream.on('response', (answered) => {
      clearTimeout(deadline);
      if (answered.statusCode === 401 && !repeated) {
        // Fire was started again, or the session ran out. One new session, one more try.
        answered.resume();
        if (session === mine) session = undefined;
        void forward(incoming, response, true, body);
        return;
      }
      const headers: Record<string, string | string[]> = {};
      for (const name of PASSED_ON) {
        const value = answered.headers[name];
        if (value !== undefined) headers[name] = value;
      }
      response.writeHead(answered.statusCode ?? 502, headers);
      answered.on('error', () => response.destroy());
      answered.pipe(response);
    });
    upstream.end(body);
  }

  /** The body of a command, read to its end; `undefined` when it does not arrive whole. */
  function bodyOf(incoming: IncomingMessage): Promise<Buffer | undefined> {
    return new Promise((resolve) => {
      const chunks: Buffer[] = [];
      let size = 0;
      incoming.on('data', (chunk: Buffer) => {
        size += chunk.length;
        if (size <= MAX_BODY_BYTES) chunks.push(chunk);
      });
      incoming.on('end', () => resolve(size <= MAX_BODY_BYTES ? Buffer.concat(chunks) : undefined));
      incoming.on('error', () => resolve(undefined));
    });
  }

  return (incoming, response, next) => {
    const url = incoming.url ?? '';
    if (!url.startsWith(PREFIX)) {
      next();
      return;
    }
    const port = incoming.socket.localPort;
    // The order is Fire's: `Host`, then `Origin` and the fetch metadata, and only then the method.
    const hosts = values(incoming, 'host');
    const host = hosts[0];
    if (port === undefined || hosts.length !== 1 || host === undefined || !isOwnHost(host, port)) {
      answer(response, 'HOST_NOT_ALLOWED');
      return;
    }
    if (!isLoopback(incoming.socket.remoteAddress)) {
      answer(response, 'HOST_NOT_ALLOWED');
      return;
    }
    const origins = values(incoming, 'origin');
    if (origins.length > 1 || (origins[0] !== undefined && !isOwnOrigin(origins[0], port))) {
      answer(response, 'ORIGIN_NOT_ALLOWED');
      return;
    }
    const sites = values(incoming, 'sec-fetch-site');
    if (sites.length > 1 || (sites[0] !== undefined && sites[0] !== 'same-origin' && sites[0] !== 'none')) {
      answer(response, 'ORIGIN_NOT_ALLOWED');
      return;
    }
    // The page never asks for a token: neither route is passed on, whatever the method.
    if (TOKEN_ROUTES.includes(url.split('?')[0] ?? '')) {
      answer(response, 'ROUTE_NOT_FORWARDED');
      return;
    }
    if (incoming.method === 'GET') {
      void forward(incoming, response, false);
      return;
    }
    if (incoming.method !== 'POST' || !isWriting(url, writing)) {
      answer(response, 'METHOD_NOT_ALLOWED');
      return;
    }
    // A command comes from the development server's own page, which always says where it is.
    if (origins.length !== 1) {
      answer(response, 'ORIGIN_NOT_ALLOWED');
      return;
    }
    // Its length is stated, and small: judged from the headers, before anything is read.
    const lengths = values(incoming, 'content-length');
    const stated = lengths[0];
    if (
      values(incoming, 'transfer-encoding').length > 0 ||
      lengths.length > 1 ||
      (stated !== undefined && (!/^[0-9]{1,6}$/.test(stated) || Number(stated) > MAX_BODY_BYTES))
    ) {
      answer(response, 'BODY_TOO_LARGE');
      return;
    }
    void bodyOf(incoming).then((body) => {
      if (body === undefined) {
        answer(response, 'BODY_TOO_LARGE');
        return;
      }
      void forward(incoming, response, false, body);
    });
  };
}
