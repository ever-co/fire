// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// What was measured, drawn from documents the stand-in path made (spec F13, D-F13-28): the
// tuning and the benchmark records of `apps/web/testdata/measured/`, made by
// `crates/fire-bench/tests/benchmark.rs` (`FIRE_UPDATE_VIEW_FIXTURES=1`), and the status, the
// services and the active configuration a real `fire serve` sent in
// `crates/fire-cli/tests/serve_endpoint.rs`. None of them was typed.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import type { ActiveConfig, RunBench, Services, Tuning } from '../shared/api/fire-v1.gen';
import { draw as render } from '../test/dom';
import { MeasuredSection } from './sections/Measured';

const FOLDER = `${resolve(dirname(fileURLToPath(import.meta.url)), '../../testdata/measured')}/`;
const stored = <T,>(name: string): { kind: 'document'; document: T } => ({
  kind: 'document',
  document: JSON.parse(readFileSync(`${FOLDER}${name}.json`, 'utf8')) as T
});

describe('what was measured', () => {
  const tuning = stored<Tuning>('tuning');
  const bench = stored<RunBench>('bench');

  it('draws every configuration tried, and one that failed or was cut as such, never as nought', () => {
    const page = render(() => (
      <MeasuredSection served runOpen servesServing tuning={tuning} bench={bench} services={stored<Services>('services')} active={stored<ActiveConfig>('active')} />
    ));
    const trials = page.querySelectorAll('svg g.trial');
    expect(trials.length).toBe(tuning.document.rows.length);
    for (const row of tuning.document.rows) {
      const drawn = page.querySelector(`svg g.trial[data-position="${String(row.position)}"]`);
      expect(drawn).not.toBeNull();
      const number = String(row.position + 1);
      expect(drawn?.querySelector('.trial-number')?.textContent).toBe(number);
      const label = page.querySelectorAll('table.trials th[scope="row"]')[row.position];
      expect(label?.querySelector('.trial-number')?.textContent).toBe(number);
      expect(label?.textContent).toContain(drawn?.querySelector('title')?.textContent);
      if (row.value === undefined || row.value === null) {
        // No bar at all: the word for what became of it.
        expect(drawn?.querySelector('rect')).toBeNull();
        expect(drawn?.querySelector('.no-figure')?.textContent).toBe(row.outcome === 'cut' ? 'cut' : 'failed');
      } else {
        expect(drawn?.querySelector('rect')).not.toBeNull();
      }
    }
    // The fixture holds one of each: kept, failed and cut.
    const outcomes = tuning.document.rows.map((row) => row.outcome).sort();
    expect(outcomes).toEqual(['cut', 'failed', 'kept']);
    // The one kept is marked, and its spread is drawn from its benchmark record.
    const kept = page.querySelector('svg g.trial.kept');
    expect(kept?.querySelector('.kept-mark')).not.toBeNull();
    expect(kept?.querySelector('line.spread')).not.toBeNull();
    // The plan's own figure is a line across the chart.
    expect(page.querySelector('svg g.base line')).not.toBeNull();
    // The table says the same, with no figure where there is none.
    const cells = [...page.querySelectorAll('table tbody tr[data-outcome]')].map((row) => row.children[1]?.textContent);
    expect(cells.filter((cell) => cell === 'no figure').length).toBe(2);
  });

  it('keeps long configuration names in the table and gives each chart trial room', () => {
    const example = tuning.document.rows[0]!;
    const rows = Array.from({ length: 10 }, (_, position) => ({
      ...example, position, knobs: { batch: 2048, cache_type: 'f16', flash_attn: 'auto', spec_type: 'ngram-simple', threads: 6, ubatch: 512 }
    }));
    const many = { ...tuning, document: { ...tuning.document, rows } };
    const page = render(() => (
      <MeasuredSection served runOpen servesServing tuning={many} bench={bench} services={stored<Services>('services')} active={stored<ActiveConfig>('active')} />
    ));
    const svg = page.querySelector('.tuning-chart svg');
    expect(svg?.querySelector('.trial title')?.textContent).toContain('ngram-simple');
    expect(svg?.querySelector('.trial .trial-number')?.textContent).toBe('1');
    expect(svg?.querySelectorAll('text.trial-number')[9]?.textContent).toBe('10');
    expect(Number(svg?.getAttribute('viewBox')?.split(' ')[2])).toBeGreaterThanOrEqual(840);
    expect(page.querySelector('.trials tbody')?.textContent).toContain('ngram-simple');
  });

  it('shows the benchmark beside the estimate with its evidence, and what is serving', () => {
    const page = render(() => (
      <MeasuredSection served runOpen servesServing tuning={tuning} bench={bench} services={stored<Services>('services')} active={stored<ActiveConfig>('active')} />
    ));
    const rows = page.querySelectorAll('table.bench tbody tr');
    expect(rows.length).toBe(bench.document.records.length);
    const first = rows[0]?.textContent ?? '';
    expect(first).toContain(bench.document.records[0]?.record_id ?? 'a record id');
    // The estimate that stood, and the word for its level.
    expect(page.querySelector('table.bench')?.textContent).toContain('9.5');
    expect(page.querySelectorAll('ul.services li').length).toBeGreaterThan(0);
    expect(page.querySelector('ul.active')?.textContent).toContain('kept loaded');
  });

  // Spec F06, D-F06-104 (the knowledge base's R-K16-3): a measurement whose requirement did not
  // hold, or could not be judged, holds no setup and counts for nothing, and the page says both.
  it('says what a measurement taken on a machine the benchmark does not accept does: nothing, and why', () => {
    const records = bench.document.records;
    const marked = { kind: 'document', document: { records: records.map((record, index) => ({ ...record, require: { ...record.require, held: index === 0 ? 'not_met' : index === 1 ? 'unknown' : record.require.held } })) } } as const;
    const page = render(() => (
      <MeasuredSection served runOpen servesServing tuning={tuning} bench={marked as typeof bench} services={stored<Services>('services')} active={stored<ActiveConfig>('active')} />
    ));
    const said = page.querySelector('[data-kind="not-counted"]')?.textContent ?? '';
    expect(said).toBe(words.measured.notCounted({ n: '2', count: 2 }));
    expect(said).toContain('change no estimate');
    // Every record is still in the table: kept, not hidden.
    expect(page.querySelectorAll('table.bench tbody tr').length).toBe(records.length);
    // With every requirement held, nothing is said.
    const held = render(() => (
      <MeasuredSection served runOpen servesServing tuning={tuning} bench={bench} services={stored<Services>('services')} active={stored<ActiveConfig>('active')} />
    ));
    expect(held.querySelector('[data-kind="not-counted"]')).toBeNull();
  });

  it('says plainly when a run has not tuned and when nothing is set up', () => {
    const notFound = { kind: 'refused', refusal: { by: 'fire', status: 404, code: 'not_found', reason: null, message: 'no such path' } } as const;
    const page = render(() => (
      <MeasuredSection served runOpen servesServing tuning={notFound} bench={{ kind: 'document', document: { records: [] } }} services={{ kind: 'document', document: { services: [] } }} active={notFound} />
    ));
    const text = page.textContent ?? '';
    expect(text).toContain('This run has not tuned.');
    expect(text).toContain('This run has not measured anything.');
    expect(text).toContain('No engine is running.');
    expect(text).toContain('Nothing is set up.');
    expect(page.querySelector('svg')).toBeNull();
  });
});
