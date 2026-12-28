// SPDX-License-Identifier: Apache-2.0
// The recordings, for tests (spec F13, D-F13-20).
//
// A test reads what a real `fire serve` sent, through the real forwarder. A recording that is
// not there is a failure, never a skip: every function here throws when a file is missing.

import { readdirSync, readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import type { Fetch } from '../shared/api/client';

export interface Exchange {
  name: string;
  file: string;
  to: 'forwarder' | 'fire';
  method: string;
  path: string;
  sent: Record<string, string>;
  status: number;
  content_type: string | null;
}

export interface Recording {
  set: string;
  recorded_at: string;
  fire: { version: string; commit: string; channel: string; profile: string; target: string } | null;
  kb: { release: number | null; channel: string | null; source_commit: string | null } | null;
  exchanges: Exchange[];
}

// Built from the path of this file, not from a URL object: a test that runs in a document has
// the document's own URL class, which is not the one the file system reads.
const ROOT = `${resolve(dirname(fileURLToPath(import.meta.url)), '../../fixtures')}/`;

/** Every set of recordings the repository holds. */
export function sets(): string[] {
  return readdirSync(ROOT, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)
    .sort();
}

export function folder(set: string): string {
  return `${ROOT}${set}/`;
}

export function recording(set: string): Recording {
  return JSON.parse(readFileSync(`${folder(set)}recording.json`, 'utf8')) as Recording;
}

/** One recorded exchange, by its name. */
export function exchange(set: string, name: string): Exchange {
  const found = recording(set).exchanges.find((one) => one.name === name);
  if (found === undefined) throw new Error(`the set ${set} has no recording named ${name}`);
  return found;
}

/** The bytes of one recorded body, exactly as they were served. */
export function bytes(set: string, name: string): Uint8Array<ArrayBuffer> {
  return new Uint8Array(readFileSync(`${folder(set)}${exchange(set, name).file}`));
}

export function text(set: string, name: string): string {
  return new TextDecoder().decode(bytes(set, name));
}

/** A recorded body, parsed. For reading a value to compare the page against. */
export function document<T>(set: string, name: string): T {
  return JSON.parse(text(set, name)) as T;
}

/** The recorded answer to one exchange, as a response. */
export function response(set: string, name: string): Response {
  const recorded = exchange(set, name);
  const body = bytes(set, name);
  return new Response(body.length === 0 ? null : body, {
    status: recorded.status,
    headers: recorded.content_type === null ? {} : { 'content-type': recorded.content_type }
  });
}

/**
 * A `fetch` that answers from one set: each address gets the answer that was recorded for it
 * through the forwarder with nothing unusual sent. An address the set did not record throws, so
 * a test cannot pass on an answer nobody saw.
 */
export function replay(set: string, seen: string[] = []): Fetch {
  const plain = recording(set).exchanges.filter(
    (one) => one.to === 'forwarder' && one.method === 'GET' && Object.keys(one.sent).every((name) => name === 'host' || name === 'accept')
  );
  return (input) => {
    const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
    seen.push(path);
    const recorded = plain.find((one) => one.path === path);
    if (recorded === undefined) return Promise.reject(new Error(`the set ${set} holds no recording of ${path}`));
    return Promise.resolve(response(set, recorded.name));
  };
}
