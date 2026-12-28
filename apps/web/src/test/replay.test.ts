// SPDX-License-Identifier: Apache-2.0
// The replay of a flow (spec F13, D-F13-53, A-F13-31): over a small flow written for this test
// (`testdata/replay/sample/`), it answers in the recorded order, keeps a document's last answer,
// writes down a body that differs, a request the recording lacks and a command sent once too
// often, and feeds the stream as the flow reaches each piece.

import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { replayFlow, sameBody } from './replay';

const ROOT = `${resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/replay')}/`;
const json = async (response: Response): Promise<unknown> => JSON.parse(await response.text()) as unknown;

async function readStream(response: Response, until: (text: string) => boolean): Promise<string> {
  const reader = (response.body as ReadableStream<Uint8Array>).getReader();
  let text = '';
  while (!until(text)) {
    const chunk = await reader.read();
    if (chunk.done) break;
    text += new TextDecoder().decode(chunk.value);
  }
  reader.releaseLock();
  return text;
}

describe('a replayed flow', () => {
  it('answers each route in the recorded order, and a document read again with its last answer', async () => {
    const { fetch, problems } = replayFlow('sample', ROOT);
    expect(await json(await fetch('/fire/v1/status'))).toEqual({ state: 'new', n: 1 });
    expect((await fetch('/fire/v1/kb/sync', { method: 'POST' })).status).toBe(202);
    expect(await json(await fetch('/fire/v1/status'))).toEqual({ state: 'unconfigured', n: 2 });
    expect(await json(await fetch('/fire/v1/status'))).toEqual({ state: 'unconfigured', n: 2 });
    expect(problems).toEqual([]);
  });

  it('writes down a command whose body differs, one the recording lacks, and one sent once too often', async () => {
    const { fetch, problems, asked } = replayFlow('sample', ROOT);
    await fetch('/fire/v1/runs', { method: 'POST', body: '{"intent":"balanced","kind":"setup"}' });
    expect(problems).toEqual([]);
    await fetch('/fire/v1/runs', { method: 'POST', body: '{"kind":"setup","intent":"faster"}' }).catch(() => undefined);
    await fetch('/fire/v1/keys', { method: 'POST', body: '{}' }).catch(() => undefined);
    expect(problems).toEqual([
      'POST /fire/v1/runs was sent more often than the recording sample holds',
      'POST /fire/v1/keys is not in the recording sample'
    ]);
    const second = replayFlow('sample', ROOT);
    await second.fetch('/fire/v1/runs', { method: 'POST', body: '{"kind":"setup","intent":"faster"}' });
    expect(second.problems).toEqual(['POST /fire/v1/runs sent {"kind":"setup","intent":"faster"}, and the recording holds {"kind":"setup","intent":"balanced"}']);
    expect(asked.map((one) => `${one.method} ${one.path}`)).toEqual(['POST /fire/v1/runs', 'POST /fire/v1/runs', 'POST /fire/v1/keys']);
  });

  it('feeds the stream in its bytes, each piece once the flow has reached it', async () => {
    const { fetch } = replayFlow('sample', ROOT);
    const stream = await fetch('/fire/v1/events');
    const hello = await readStream(stream, (text) => text.includes('\n\n'));
    expect(hello).toContain('event: hello');
    expect(hello).not.toContain('event: operation');
    await fetch('/fire/v1/status');
    await fetch('/fire/v1/kb/sync', { method: 'POST' });
    const rest = await readStream(stream, (text) => text.includes('event: operation'));
    expect(rest).toContain('"state":"succeeded"');
  });

  it('takes two bodies for the same when they hold the same document', () => {
    expect(sameBody('{"a":1,"b":[1,2]}', '{ "b": [1, 2], "a": 1 }')).toBe(true);
    expect(sameBody('{"a":1}', '{"a":2}')).toBe(false);
    expect(sameBody(undefined, undefined)).toBe(true);
    expect(sameBody(undefined, '{}')).toBe(false);
  });
});
