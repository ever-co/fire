// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// `parts/chart` (spec F14, D-F14-20), over series a real `fire serve` sent in `dash-usage`:
// a moment missing at the series' step breaks the line and is "not reported" in the table; the table
// is the document point for point; series of different units are never on one chart; a series longer
// than the limit is drawn as its table only; series are told apart by dash as well as colour; and
// nothing animates.

import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { board as words } from '../i18n/locale';
import type { SeriesDocument } from '../shared/api/fire-v1.gen';
import { all, draw, read } from '../test/dom';
import { document as recorded } from '../test/recordings';
import { Chart, formatted, runsOf, unitOf, type Line } from './parts/Chart';
import { POINTS_DRAWN_AT_MOST } from './parts/limits';
import { groupsOf } from './pages/System';

const SET = 'dash-usage';
const series = (name: string): SeriesDocument => recorded<SeriesDocument>(SET, name);
const lineOf = (document: SeriesDocument, label: string): Line => ({ label, points: document.points, step_s: document.step_s });

describe('a chart is a picture of a table the server sent (D-F14-20)', () => {
  it('a_null_is_a_gap_in_the_line_and_not_reported_in_the_table', () => {
    const available = series('series-live-memory.available_bytes');
    const total = series('series-live-memory.total_bytes');
    expect(total.points.length).toBeGreaterThan(2);
    // The server leaves out a moment it has no figure for (F18 D-F18-7): one taken out of the middle.
    const middle = Math.floor(total.points.length / 2);
    const missing = total.points[middle]?.[0] ?? '';
    const withGap: Line = { label: 'total', points: total.points.filter((_, index) => index !== middle), step_s: total.step_s };
    const asSent = runsOf(lineOf(total, 'total')).length;
    expect(runsOf(withGap)).toHaveLength(asSent + 1);
    const root = draw(() => <Chart lines={[lineOf(available, 'available'), withGap]} unit="bytes" caption="Main memory" range="the last fifteen minutes" />);
    // One mark per run: the line is broken at each gap, never drawn across it.
    expect(all(root, 'svg.chart .series-2')).toHaveLength(asSent + 1);
    expect(all(root, 'svg.chart .series-1')).toHaveLength(runsOf(lineOf(available, 'available')).length);
    const row = all(root, 'tbody tr').find((one) => one.querySelector('time')?.getAttribute('datetime') === missing);
    expect(row).toBeDefined();
    expect(read(row?.querySelectorAll('td')[1])).toBe(words.chart.notReported);
  });

  it('the_table_equals_the_document_point_for_point', () => {
    const busy = series('series-live-cpu.busy_percent');
    const unit = unitOf(busy.metric);
    const root = draw(() => <Chart lines={[lineOf(busy, 'busy')]} unit={unit} caption="Processor busy" range="the last fifteen minutes" />);
    const rows = all(root, 'tbody tr');
    expect(rows).toHaveLength(busy.points.length);
    busy.points.forEach(([at, value], index) => {
      expect(rows[index]?.querySelector('time')?.getAttribute('datetime')).toBe(at);
      expect(read(rows[index]?.querySelector('td'))).toBe(formatted(unit, value));
    });
    expect(read(root.querySelector('caption'))).toBe(words.chart.caption({ what: 'Processor busy', range: 'the last fifteen minutes' }));
    expect(root.querySelector('svg.chart')?.getAttribute('aria-hidden')).toBe('true');
  });

  it('different_units_are_never_on_one_chart', () => {
    const machine = recorded<Parameters<typeof groupsOf>[0]>(SET, 'machine');
    for (const part of groupsOf(machine)) {
      for (const group of part.groups) expect(new Set(group.metrics.map(unitOf)).size).toBe(1);
    }
  });

  it('a_series_of_more_than_the_limit_is_drawn_as_its_table', () => {
    const busy = series('series-live-cpu.busy_percent');
    // The recorded points, again and again at the series' step, past the limit.
    const start = new Date(busy.points[0]?.[0] ?? '').getTime();
    const points: [string, number][] = Array.from({ length: POINTS_DRAWN_AT_MOST + 1 }, (_, index) => [
      new Date(start + index * busy.step_s * 1000).toISOString(),
      busy.points[index % busy.points.length]?.[1] ?? 0
    ]);
    const root = draw(() => <Chart lines={[{ label: 'busy', points, step_s: busy.step_s }]} unit="percent" caption="Processor busy" range="the last day" />);
    expect(root.querySelector('svg.chart')).toBeNull();
    expect(read(root)).toContain(words.chart.tooLong);
    expect(all(root, 'tbody tr')).toHaveLength(POINTS_DRAWN_AT_MOST + 1);
  });

  it('series_are_told_apart_by_dash_as_well_as_colour', () => {
    const available = series('series-live-memory.available_bytes');
    const total = series('series-live-memory.total_bytes');
    const root = draw(() => <Chart lines={[lineOf(available, 'available'), lineOf(total, 'total')]} unit="bytes" caption="Main memory" range="the last fifteen minutes" />);
    const first = root.querySelector('svg.chart .series-1');
    const second = root.querySelector('svg.chart .series-2');
    expect(first?.getAttribute('stroke-dasharray')).not.toBe(second?.getAttribute('stroke-dasharray'));
    // The legend is text, each entry with its line's dash.
    expect(all(root, '.legend li').map((one) => read(one))).toEqual(['available', 'total']);
    expect(all(root, '.legend line').map((one) => one.getAttribute('stroke-dasharray'))).toEqual([
      first?.getAttribute('stroke-dasharray'),
      second?.getAttribute('stroke-dasharray')
    ]);
  });

  it('nothing_animates', () => {
    const busy = series('series-live-cpu.busy_percent');
    const root = draw(() => <Chart lines={[lineOf(busy, 'busy')]} unit="percent" caption="Processor busy" range="the last fifteen minutes" />);
    expect(all(root, 'animate, animateTransform, animateMotion, set')).toEqual([]);
    const css = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), '../shared/styles.css'), 'utf8');
    const chartRules = css.split('}').filter((rule) => /\.chart|\.series|\.legend/.test(rule));
    for (const rule of chartRules) expect(rule).not.toMatch(/transition|animation/);
  });
});
