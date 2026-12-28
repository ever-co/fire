// SPDX-License-Identifier: Apache-2.0
// The run logs the nightly hands the knowledge base (spec F20, D-F20-55; K16 `R-K16-4`), made
// from a journal a real `fire serve` recorded (`apps/web/fixtures/setup-elevated`).
//
//   node --test "nightly/*.test.ts"

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { FORMS, osOf, runLogs, type JournalRecord } from './run-logs.ts';

const FIXTURES = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..', 'web', 'fixtures');
const journal = (set: string, name: string): JournalRecord[] =>
  (JSON.parse(readFileSync(join(FIXTURES, set, `${name}.json`), 'utf8')) as { records: JournalRecord[] }).records;
const WHERE = { os: 'linux ubuntu 24.04', date: '2026-11-21', fireVersion: '0.2.0-edge.1300' };

test('one document for each variant the run carried out, in the order it reached them', () => {
  const records = journal('setup-elevated', 'run-2-done.journal');
  const logs = runLogs(records, WHERE);
  // Fire's own steps — the store's, the publication's — come from no recipe variant, and are no recipe's evidence.
  const variants = [
    ...new Set(records.flatMap((record) => (record.kind === 'step' && record.step?.variant !== undefined ? [`${String(record.step.recipe)}#${record.step.variant}`] : [])))
  ];
  assert.ok(records.some((record) => record.kind === 'step' && record.step?.variant === undefined), 'the recorded run has steps of Fire’s own');
  assert.deepEqual(
    logs.map((log) => `${log.recipe}#${log.variant}`),
    variants
  );
  assert.ok(logs.length >= 2, 'the recorded run carried out an install and a serve at least');
  const run = records.find((record) => record.run_id !== undefined)?.run_id ?? '';
  assert.deepEqual(
    logs.map((log) => log.run_id),
    logs.map((_, index) => `${run}-${String(index + 1)}`)
  );
});

test('each document is what the knowledge base’s schema asks of a recorded run', () => {
  for (const log of runLogs(journal('setup-elevated', 'run-2-done.journal'), WHERE)) {
    assert.equal(log.schema, 'ever-fire/run@1');
    assert.equal(log.source, 'ours');
    assert.equal(log.class, 'cpu.xs');
    assert.equal(log.kb_release, 66);
    assert.equal(log.outcome, 'ok');
    assert.match(log.recipe, FORMS.recipe);
    assert.match(log.variant, FORMS.slug);
    assert.match(log.run_id, FORMS.run_id);
    assert.ok(log.steps.length > 0);
    for (const step of log.steps) {
      assert.match(step.id, FORMS.slug);
      assert.equal(step.result, 'ok');
      assert.ok(step.duration_ms === undefined || Number.isInteger(step.duration_ms));
    }
    // Nothing the schema does not name: it allows no other member at the top or in a step.
    assert.deepEqual(
      Object.keys(log).filter((name) => !['schema', 'run_id', 'source', 'recipe', 'variant', 'class', 'os', 'date', 'outcome', 'fire_version', 'kb_release', 'steps'].includes(name)),
      []
    );
  }
});

test('a step that began and has no result fails its variant, and a failed result does too', () => {
  const records = journal('setup-refusals', 'run-2-declined.journal');
  const logs = runLogs(records, WHERE);
  assert.ok(logs.some((log) => log.outcome === 'failed'), 'the declined prompt failed a step of the elevated run');
  const cut = journal('setup-elevated', 'run-2-done.journal');
  const lastResult = cut.map((record) => record.kind === 'result' && record.step?.variant !== undefined).lastIndexOf(true);
  const stopped = runLogs([...cut.slice(0, lastResult), ...cut.slice(lastResult + 1)], WHERE);
  assert.equal(stopped.at(-1)?.outcome, 'failed');
  assert.equal(stopped.at(-1)?.steps.at(-1)?.result, 'failed');
});

test('what the schema would refuse is refused here, before it is handed on', () => {
  const records = journal('setup-elevated', 'run-2-done.journal');
  assert.throws(() => runLogs(records, { ...WHERE, os: 'Ubuntu 24.04' }), /os "Ubuntu 24.04"/);
  assert.throws(() => runLogs(records, { ...WHERE, date: '21/11/2026' }), /date/);
  assert.throws(() => runLogs(records.filter((record) => record.outputs?.['code'] !== 'profile_recorded'), WHERE), /hardware class/);
});

test('the system is written as the knowledge base writes one', () => {
  assert.equal(osOf('PRETTY_NAME="Ubuntu 24.04.3 LTS"\nNAME="Ubuntu"\nVERSION_ID="24.04"\nID=ubuntu\n'), 'linux ubuntu 24.04');
  assert.equal(osOf('ID="rocky"\nVERSION_ID="9.6"\n'), 'linux rocky 9.6');
  assert.equal(osOf(''), 'linux');
});
