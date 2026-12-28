// SPDX-License-Identifier: Apache-2.0
// Fire's side of a failed test (spec F20, D-F20-56, A-F20-36): bounded, and with no credential in it.
//
//   node --test "src/*.test.ts"

import assert from 'node:assert/strict';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { test } from 'node:test';

import { fireSide, JOURNAL_RECORDS, lastLines, LINE_CHARS, MASK, OUTPUT_LINES, redacted } from './fire-side.ts';

const ADMIN = `fire_adm_${'a1'.repeat(32)}`;
const KEY = `fire_key_${'b2'.repeat(32)}`;

test('every credential of Fire’s shape, a Bearer value and a given secret are taken out', () => {
  const text = [
    `the key ${KEY} pinned`,
    `a launch fire_lch_${'c3'.repeat(32)}, a session fire_ses_${'d4'.repeat(32)}, a controller fire_ctl_${'e5'.repeat(32)}`,
    'Authorization: Bearer some-opaque-value',
    `"command": "curl -H \\"Authorization: Bearer ${KEY}\\""`,
    'a word like fire_key_ alone, and fire_adm_short, stay'
  ].join('\n');
  const out = redacted(text, ['the-secret-itself']);
  for (const secret of [KEY, 'fire_lch_c3', 'fire_ses_d4', 'fire_ctl_e5', 'some-opaque-value']) assert.ok(!out.includes(secret), `${secret} is left: ${out}`);
  assert.ok(out.includes(`the key ${MASK} pinned`), out);
  assert.ok(out.includes('fire_key_ alone') && out.includes('fire_adm_short'), out);
  assert.equal(redacted('it holds the-secret-itself here', ['the-secret-itself']), `it holds ${MASK} here`);
});

test('only the newest lines are kept, each cut at its bound', () => {
  const text = Array.from({ length: 100 }, (_, index) => `line ${String(index)}`).join('\n');
  assert.deepEqual(lastLines(text, 3), ['line 97', 'line 98', 'line 99']);
  const [long] = lastLines('x'.repeat(LINE_CHARS * 2), 1);
  assert.ok(long !== undefined && long.length < LINE_CHARS + 20 && long.endsWith('(cut)'), long);
});

test('a credential the cut goes through is taken out whole before the line is cut', () => {
  // The key starts a few characters before the cut, so that what is left of it would be too short to be known.
  for (const before of [LINE_CHARS - 12, LINE_CHARS - 1, LINE_CHARS - 9]) {
    const line = `${'x'.repeat(before)}${KEY} and more`;
    const [cut] = lastLines(line, 1);
    assert.ok(cut !== undefined && !cut.includes('fire_key_') && !cut.includes('b2b2'), `${String(before)}: ${cut ?? ''}`);
  }
  // A secret handed in is taken out before the cut too.
  const [own] = lastLines(`${'y'.repeat(LINE_CHARS - 5)}${ADMIN}`, 1, [ADMIN]);
  assert.ok(own !== undefined && !own.includes('a1a1') && !own.includes('fire_adm'), own ?? '');
});

test('Fire’s side: the status, the run, its newest journal records and the server’s last lines, with no credential', async () => {
  const records = Array.from({ length: JOURNAL_RECORDS + 10 }, (_, index) => ({ seq: index, kind: 'step', outputs: { key: KEY } }));
  const asked: string[] = [];
  const server = createServer((request: IncomingMessage, answer: ServerResponse) => {
    asked.push(`${request.url ?? ''} ${request.headers.authorization === `Bearer ${ADMIN}` ? 'with the token' : 'without'}`);
    const body =
      request.url === '/fire/v1/status'
        ? { state: 'setting_up', version: '0.2.0', setup: { run_id: 'run_01TEST', writer: 'self' } }
        : request.url === '/fire/v1/runs/run_01TEST'
          ? { run_id: 'run_01TEST', state: 'RUNNING', note: `the admin token ${ADMIN}` }
          : request.url === '/fire/v1/runs/run_01TEST/journal'
            ? { records }
            : undefined;
    answer.writeHead(body === undefined ? 404 : 200, { 'content-type': 'application/json' });
    answer.end(JSON.stringify(body ?? { error: 'not found' }));
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  try {
    const { port } = server.address() as AddressInfo;
    const printed = Array.from({ length: OUTPUT_LINES + 40 }, (_, index) => `line ${String(index)} said ${KEY}`).join('\n');
    const side = await fireSide({ base: `http://127.0.0.1:${String(port)}/fire/v1`, token: () => ADMIN, printed });
    assert.deepEqual(asked, ['/fire/v1/status with the token', '/fire/v1/runs/run_01TEST with the token', '/fire/v1/runs/run_01TEST/journal with the token']);
    assert.ok(!side.includes(ADMIN) && !side.includes(KEY), side);
    assert.ok(side.includes('state `setting_up`') && side.includes('"state":"RUNNING"'), side);
    // The newest records and lines only.
    assert.ok(side.includes(`"seq":${String(JOURNAL_RECORDS + 9)}`) && !side.includes('"seq":9,'), side);
    assert.ok(side.includes(`line ${String(OUTPUT_LINES + 39)} said`) && !side.includes('line 39 said'), side);
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test('with no server, or a server that does not answer, Fire’s side says so and still holds the output', async () => {
  const none = await fireSide({ base: undefined, token: () => ADMIN, printed: `ended with ${KEY}` });
  assert.ok(none.includes('No server was running') && none.includes(`ended with ${MASK}`), none);
  const gone = await fireSide({ base: 'http://127.0.0.1:9/fire/v1', token: () => ADMIN, printed: '' });
  assert.ok(gone.includes('no answer:') && !gone.includes(ADMIN), gone);
});
