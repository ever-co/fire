// SPDX-License-Identifier: Apache-2.0
// The recording-drift gate's own tests (spec F20, A-F20-30, A-F20-37), on copies of the committed sets.
//
//   node --test "drift/*.test.ts"
//
// Nothing is recorded here: a committed set stands for what Fire answers now, and a copy of it
// with one thing changed stands for a committed set that has drifted. The gate must name the
// place — the set, the exchange and the pointer — and nothing else.

import assert from 'node:assert/strict';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { compare, Removals, sentence, type MachineDependent } from './compare.ts';
import { judge, machineDependent } from './judge.ts';
import { contractWords, Ids, normalSet, normalStream, outlineOf } from './normal.ts';
import { SETS } from './record.ts';

const FIXTURES = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..', 'web', 'fixtures');
const scratch = mkdtempSync(join(tmpdir(), 'fire-drift-test-'));
after(() => rmSync(scratch, { recursive: true, force: true }));

const words = contractWords();

/** A copy of one committed set, to change. */
function copyOf(set: string, name: string): string {
  const folder = join(scratch, name);
  cpSync(join(FIXTURES, set), join(folder, set), { recursive: true });
  return folder;
}

function edit(file: string, change: (document: Record<string, unknown>) => void): void {
  const document = JSON.parse(readFileSync(file, 'utf8')) as Record<string, unknown>;
  change(document);
  writeFileSync(file, JSON.stringify(document));
}

test('every committed set that is a flow has the normal form of itself, and the list is needed', () => {
  const judged = judge(SETS, FIXTURES, FIXTURES, machineDependent());
  assert.deepEqual(judged.differences.map(sentence), []);
  assert.deepEqual(judged.unused, []);
});

test('a field removed from a committed body is named: set, exchange, pointer', () => {
  const drifted = copyOf('setup-first-run', 'field-removed');
  edit(join(drifted, 'setup-first-run', 'status-new.json'), (status) => {
    assert.ok('api_version' in status, 'the recorded status has no api_version to remove');
    delete status['api_version'];
  });
  const judged = judge(['setup-first-run'], drifted, FIXTURES, []);
  assert.deepEqual(judged.differences, [
    { set: 'setup-first-run', exchange: 'status-new', pointer: '/api_version', says: 'is sent now, and the committed set does not hold it' }
  ]);
  // And the other way round: the server stopped sending what the committed set holds.
  const stopped = judge(['setup-first-run'], FIXTURES, drifted, []);
  assert.deepEqual(stopped.differences.map(sentence), ['setup-first-run / status-new /api_version: is in the committed set, and is not sent now']);
});

test('a status changed in a committed recording.json is named', () => {
  const drifted = copyOf('setup-first-run', 'status-changed');
  edit(join(drifted, 'setup-first-run', 'recording.json'), (recording) => {
    const exchange = (recording['exchanges'] as { name: string; status: number }[]).find((one) => one.name === 'kb-not-synced');
    assert.equal(exchange?.status, 409);
    if (exchange !== undefined) exchange.status = 200;
  });
  const judged = judge(['setup-first-run'], drifted, FIXTURES, []);
  assert.deepEqual(judged.differences.map(sentence), [
    'setup-first-run / kb-not-synced: was "kb-not-synced GET /fire/v1/kb 200 application/json" and is now "kb-not-synced GET /fire/v1/kb 409 application/json"'
  ]);
});

test('an entry of the list that takes nothing out is itself a failure', () => {
  const idle = { set: 'setup-first-run', exchange: 'status-new', pointer: '/no_such_member', reason: 'a test' };
  const used = { set: '*', exchange: 'status-new', pointer: '/api_version', reason: 'a test' };
  const judged = judge(['setup-first-run'], FIXTURES, FIXTURES, [idle, used]);
  assert.deepEqual(judged.unused, [idle]);
});

test('an entry takes its pointer, and everything below it, out of both sides', () => {
  const drifted = copyOf('setup-first-run', 'entry');
  edit(join(drifted, 'setup-first-run', 'status-new.json'), (status) => {
    status['setup'] = { ...(status['setup'] as object), added: { deep: true } };
  });
  assert.equal(judge(['setup-first-run'], FIXTURES, drifted, []).differences.length, 1);
  const entry = { set: 'setup-first-run', exchange: 'status-new', pointer: '/setup/added', reason: 'a test' };
  const judged = judge(['setup-first-run'], FIXTURES, drifted, [entry]);
  assert.deepEqual(judged.differences, []);
  assert.deepEqual(judged.unused, []);
});

test('an exchange the flow makes only where the machine has the hardware is the machine’s own, by an entry that names it', () => {
  // A machine with no graphics adapter: the flow asks no series of a device.
  const bare = copyOf('dash-usage', 'no-adapter');
  edit(join(bare, 'dash-usage', 'recording.json'), (recording) => {
    const exchanges = recording['exchanges'] as { name: string }[];
    const kept = exchanges.filter((one) => !/^series-.*-device\./.test(one.name));
    assert.ok(kept.length < exchanges.length, 'the committed set holds no series of a device');
    recording['exchanges'] = kept;
  });
  const without = machineDependent().filter((entry) => entry.itself !== true);
  const missed = judge(['dash-usage'], FIXTURES, bare, without).differences;
  assert.ok(missed.length > 0 && missed.every((one) => /^series-.*-device\./.test(one.exchange)), missed.map(sentence).join('\n'));
  assert.deepEqual(judge(['dash-usage'], FIXTURES, bare, machineDependent()).differences, []);
  // Such an entry is not held to being used: a set recorded on a machine with no adapter holds none of them.
  assert.deepEqual(judge(['dash-usage'], bare, bare, machineDependent().filter((entry) => entry.itself === true)).unused, []);
  // The name's `*` stands for any run of characters, and for nothing else of the name.
  const other = { set: 'dash-usage', exchange: 'series-*-usage.requests-9', pointer: '', reason: 'a test' };
  const one = { set: 'dash-usage', exchange: 'series-*-usage.requests-1', pointer: '/points', reason: 'a test' };
  assert.deepEqual(judge(['dash-usage'], FIXTURES, FIXTURES, [other, one]).unused, [other]);
});

/** The sets whose flows carry a run out, and so measure the benchmark and judge its requirement. */
const MEASURED = ['setup-elevated', 'setup-undo', 'setup-rerun', 'dash-served', 'dash-settings', 'dash-usage', 'dash-refusals'];

/** What the calibration judged, where the requirement held: the words a quiet runner recorded. */
const JUDGED: Record<string, string> = { speed: 'OK', working_set: 'NO_WORKING_SET', buffers: 'BELOW_PLAN' };

/** Every place of `value` where the requirement was not met, as a runner quiet enough for it records it. How many it changed. */
function heldWhereNotMet(value: unknown): number {
  if (Array.isArray(value)) return value.reduce((sum: number, one) => sum + heldWhereNotMet(one), 0);
  if (value === null || typeof value !== 'object') return 0;
  const object = value as Record<string, unknown>;
  let changed = 0;
  const require = object['require'] as { held?: unknown } | undefined;
  if (typeof require === 'object' && require !== null && require.held === 'not_met') {
    require.held = 'held';
    changed += 1;
  }
  if (object['require_held'] === 'not_met') {
    object['require_held'] = 'held';
    changed += 1;
  }
  for (const [key, word] of Object.entries(JUDGED)) {
    if (object[key] === 'REQUIREMENT_NOT_HELD') {
      object[key] = word;
      changed += 1;
    }
  }
  if ('base_value' in object && object['base_value'] === null) {
    object['base_value'] = 12.5;
    changed += 1;
  }
  // Why a record is not shared: the requirement first, then that the release is a development build.
  if (object['code'] === 'REQUIREMENT_NOT_HELD') {
    object['code'] = 'DEVELOPMENT_TRUST';
    changed += 1;
  }
  for (const one of Object.values(object)) changed += heldWhereNotMet(one);
  return changed;
}

interface RecordedExchange {
  name: string;
  file: string;
  status: number;
  content_type: string | null;
}

/**
 * Copies of `sets` as a runner quiet enough for the benchmark's requirement records them: the
 * requirement held where the committed sets say it was not met, and what follows from it — the calibration judged, its
 * document served, the tuning's base value measured, and a record not shared for the next reason.
 */
function recordedQuiet(sets: readonly string[], name: string): string {
  const folder = join(scratch, name);
  for (const set of sets) {
    cpSync(join(FIXTURES, set), join(folder, set), { recursive: true });
    let changed = 0;
    edit(join(folder, set, 'recording.json'), (recording) => {
      for (const exchange of recording['exchanges'] as RecordedExchange[]) {
        const file = join(folder, set, exchange.file);
        if (exchange.name === 'calibration') {
          assert.equal(exchange.status, 404, 'the committed set has a calibration');
          exchange.status = 200;
          writeFileSync(file, JSON.stringify({ schema_version: 1, fingerprint: 'sha256:0', updated: '2026-12-08T09:00:00Z', speeds: [], buffers: [] }));
          changed += 1;
        } else if (exchange.content_type?.startsWith('application/json') === true) {
          edit(file, (document) => {
            changed += heldWhereNotMet(document);
            // The tuning sends its base value only where the requirement held.
            if (exchange.name.endsWith('tuning') && !('base_value' in document)) {
              document['base_value'] = 12.5;
              changed += 1;
            }
          });
        }
      }
    });
    assert.ok(changed > 0, `${set}: the committed set measured no benchmark whose requirement was not met`);
  }
  return folder;
}

const requirementEntries = (): MachineDependent[] => machineDependent().filter((entry) => entry.requirement === true);
const otherEntries = (): MachineDependent[] => machineDependent().filter((entry) => entry.requirement !== true);

test('whether the benchmark’s requirement held is the recording runner’s load: held where it was not met, and what follows, make the same sets', () => {
  const quiet = recordedQuiet(MEASURED, 'requirement-held');
  // Without the entries for the requirement, every set that measured is named, and only where the requirement reaches.
  const missed = judge(MEASURED, FIXTURES, quiet, otherEntries()).differences;
  assert.deepEqual([...new Set(missed.map((one) => one.set))], MEASURED, missed.map(sentence).join('\n'));
  const reached = new Removals(requirementEntries());
  for (const one of missed) {
    const named =
      reached.isTheMachines(one.set, one.exchange, true) ||
      (one.pointer !== undefined && Object.keys(reached.from(one.set, one.exchange, { [one.pointer]: { types: [], words: [] } }, true)).length === 0);
    assert.ok(named, `not an entry for the requirement: ${sentence(one)}`);
  }
  // With them, either way round: the committed set made on an idle runner, or the one recorded now.
  assert.deepEqual(judge(MEASURED, FIXTURES, quiet, machineDependent()).differences.map(sentence), []);
  assert.deepEqual(judge(MEASURED, quiet, FIXTURES, machineDependent()).differences.map(sentence), []);
  // Each of them is needed.
  for (const entry of requirementEntries()) {
    const without = machineDependent().filter((other) => JSON.stringify(other) !== JSON.stringify(entry));
    assert.equal(without.length, machineDependent().length - 1);
    assert.ok(judge(MEASURED, FIXTURES, quiet, without).differences.length > 0, `the entry for ${entry.exchange} ${entry.pointer ?? '(itself)'} takes out nothing needed`);
  }
  // They are not held to taking something out: two runners as busy as each other measured the same outcome.
  assert.deepEqual(judge(SETS, FIXTURES, FIXTURES, machineDependent()).unused, []);
});

test('where both recordings measured the same outcome, what follows from the requirement is compared whole', () => {
  const coded = copyOf('dash-settings', 'same-outcome-code');
  edit(join(coded, 'dash-settings', 'sharing-preview.json'), (preview) => {
    const notShared = preview['not_shared'] as { code: string }[];
    assert.ok(notShared.length > 0 && notShared.every((one) => one.code === 'REQUIREMENT_NOT_HELD'), 'the committed preview shares what it measured');
    for (const one of notShared) one.code = 'DEVELOPMENT_TRUST';
  });
  assert.deepEqual(judge(['dash-settings'], coded, FIXTURES, machineDependent()).differences.map(sentence), [
    "dash-settings / sharing-preview /not_shared/*/code: of the contract's words, the committed set holds DEVELOPMENT_TRUST here that is not said now, and now REQUIREMENT_NOT_HELD is said that the committed set does not hold"
  ]);
  const served = copyOf('setup-elevated', 'same-outcome-calibration');
  edit(join(served, 'setup-elevated', 'recording.json'), (recording) => {
    const calibration = (recording['exchanges'] as RecordedExchange[]).find((one) => one.name === 'calibration');
    assert.equal(calibration?.status, 404);
    if (calibration !== undefined) calibration.status = 200;
  });
  assert.deepEqual(judge(['setup-elevated'], served, FIXTURES, machineDependent()).differences.map(sentence), [
    'setup-elevated / calibration: was "calibration GET /fire/v1/machine/calibration 200 application/json" and is now "calibration GET /fire/v1/machine/calibration 404 application/json"'
  ]);
});

test('where the outcomes differ, a change of the contract is still named', () => {
  // A member the benchmark's record no longer sends, beside the requirement held.
  const quiet = recordedQuiet(['dash-served'], 'requirement-held-and-a-field-removed');
  edit(join(quiet, 'dash-served', 'run-done.bench.json'), (bench) => {
    for (const one of bench['records'] as Record<string, unknown>[]) {
      assert.ok('load' in one, 'the committed benchmark record has no load');
      delete one['load'];
    }
  });
  assert.deepEqual(judge(['dash-served'], FIXTURES, quiet, machineDependent()).differences.map(sentence), [
    'dash-served / run-done.bench /records/*/load: is in the committed set, and is not sent now'
  ]);
  // A requirement that no longer says whether it held has no outcome: the set is compared whole, and that is named.
  const unsaid = recordedQuiet(['setup-undo'], 'requirement-unsaid');
  edit(join(unsaid, 'setup-undo', 'load.run.bench.json'), (bench) => {
    for (const one of bench['records'] as { require: Record<string, unknown> }[]) delete one.require['held'];
  });
  const said = judge(['setup-undo'], FIXTURES, unsaid, machineDependent()).differences.map(sentence);
  assert.ok(said.includes('setup-undo / load.run.bench /records/*/require/held: is in the committed set, and is not sent now'), said.join('\n'));
});

test('an exchange that is gone, one that is new, and a word of the contract said in a new place', () => {
  const drifted = copyOf('setup-refusals', 'exchanges');
  edit(join(drifted, 'setup-refusals', 'recording.json'), (recording) => {
    const exchanges = recording['exchanges'] as { name: string }[];
    recording['exchanges'] = exchanges.filter((one) => one.name !== 'cancel-again');
  });
  edit(join(drifted, 'setup-refusals', 'approval-wrong-digest.json'), (refusal) => {
    const error = refusal['error'] as { reason?: string };
    assert.equal(error.reason, 'ACTIONS_CHANGED');
    error.reason = 'CONSENT_MISSING';
  });
  const said = judge(['setup-refusals'], drifted, FIXTURES, []).differences.map(sentence);
  assert.equal(said.length, 2, said.join('\n'));
  assert.match(said[0] ?? '', /^setup-refusals \/ cancel-again: is recorded now \(cancel-again POST \/fire\/v1\/runs\/run_#1\/cancel 200 application\/json\), and the committed set does not hold it$/);
  assert.equal(
    said[1],
    'setup-refusals / approval-wrong-digest /error/reason: of the contract’s words, the committed set holds CONSENT_MISSING here that is not said now, and now ACTIONS_CHANGED is said that the committed set does not hold'.replace(
      '’',
      "'"
    )
  );
});

test('an id is its kind and the order it first appeared in; a moment is <time>', () => {
  const ids = new Ids();
  const first = 'run_01M7X48C2DJH1G6GJGR27H4GZB';
  const second = 'run_01M7X48F1HH5XMCKYZ0Y31PJ0E';
  assert.equal(ids.numbered(`/fire/v1/runs/${first}/plan`), '/fire/v1/runs/run_#1/plan');
  assert.equal(ids.numbered(`/fire/v1/runs/${second}`), '/fire/v1/runs/run_#2');
  assert.equal(ids.numbered(`/fire/v1/runs/${first}`), '/fire/v1/runs/run_#1');
  assert.equal(ids.numbered('/fire/v1/services/svc_01M7X48S7MBED32VSGHZ66NWY0/logs'), '/fire/v1/services/svc_#1/logs');
  assert.equal(
    ids.numbered('/fire/v1/telemetry/series?metric=cpu.busy_percent&from=2026-11-20T18:31:07.683Z&to=2026-11-20T18:46:07Z'),
    '/fire/v1/telemetry/series?metric=cpu.busy_percent&from=<time>&to=<time>'
  );
});

test('an outline holds the types at each pointer, array positions as *, and the contract’s words alone', () => {
  const outline = outlineOf(
    [{ state: 'DONE', kind: 'setup', name: 'Set up from the browser', runs: [{ at: null }, { at: 3 }], by: { run_01M7X48C2DJH1G6GJGR27H4GZB: true, '2026-11-20': 1 } }],
    words
  );
  assert.deepEqual(outline, {
    '': { types: ['object'], words: [] },
    '/by': { types: ['object'], words: [] },
    '/by/<day>': { types: ['number'], words: [] },
    '/by/run_*': { types: ['boolean'], words: [] },
    '/kind': { types: ['string'], words: ['setup'] },
    '/name': { types: ['string'], words: [] },
    '/runs': { types: ['array'], words: [] },
    '/runs/*': { types: ['object'], words: [] },
    '/runs/*/at': { types: ['null', 'number'], words: [] },
    '/state': { types: ['string'], words: ['DONE'] }
  });
});

test('of the stream: the events that occurred, the runs’ states in order, and nothing of the moment', () => {
  const event = (name: string, data: object): string => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`;
  const run = 'run_01M7X48C2DJH1G6GJGR27H4GZB';
  const started = event('operation', { op_id: 'op_01M7X4PCREDNFXMFF234MKRZMF', kind: 'undo', state: 'running' });
  const stream =
    event('hello', { api_version: 'v1' }) +
    event('sample', { at: '2026-11-20T18:42:07.683Z', interval_ms: 10000 }) +
    event('status', { state: 'ready' }) +
    started +
    event('state_entered', { run_id: run, from: 'WELCOME', state: 'KB_SYNC' }) +
    event('state_entered', { run_id: run, from: 'KB_SYNC', state: 'PLAN' }) +
    'event: state_entered\ndata: {"run_id":"cut off';
  const normal = normalStream(stream, words);
  assert.deepEqual(Object.keys(normal.events), ['hello', 'operation', 'state_entered']);
  assert.deepEqual(normal.events['operation']?.['/kind'], { types: ['string'], words: ['undo'] });
  assert.deepEqual(normal.runs, [['KB_SYNC', 'PLAN']]);

  // An event of the flow that no longer comes is a difference; a status or a sample more or less is not.
  const set = (text: string) => ({ set: 'a-set', exchanges: [], stream: normalStream(text, words) });
  const sampled = event('sample', { at: '2026-11-20T18:42:07.683Z', interval_ms: 10000 });
  const quiet = stream.replace(event('status', { state: 'ready' }), '').replace(sampled, '');
  assert.ok(quiet.length < stream.length - sampled.length);
  assert.deepEqual(compare(set(stream), set(quiet), new Removals([])), []);
  assert.deepEqual(compare(set(stream), set(stream.replace(started, '')), new Removals([])).map(sentence), [
    'a-set / stream:operation: is an event of the committed stream that is not sent now'
  ]);
});

test('an answer 202 is the record as it stood: its line is compared, its body is not', () => {
  const drifted = copyOf('setup-elevated', 'accepted');
  edit(join(drifted, 'setup-elevated', 'plan.json'), (run) => {
    run['state'] = 'PROBE';
    delete run['brain'];
  });
  assert.deepEqual(judge(['setup-elevated'], drifted, FIXTURES, []).differences, []);
  const normal = normalSet(join(FIXTURES, 'setup-elevated'), words);
  const plan = normal.exchanges.find((one) => one.name === 'plan');
  assert.equal(plan?.line, 'plan POST /fire/v1/runs 202 application/json');
  assert.equal(plan?.body, undefined);
  assert.ok(plan?.sent !== undefined, 'the body the command sent is outlined');
});
