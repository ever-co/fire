// SPDX-License-Identifier: Apache-2.0
// A chart is a picture of a table the server sent, and the table is beside it (spec F14, D-F14-20).
//
// One SVG per group of series of one unit: one line per series, on a time axis and a value axis
// whose first gridline is nought for counts and sizes and the lowest value otherwise, each stated in
// the axis' labels; no smoothing, no line across a gap — a moment missing at the series' step — and
// no animation. The series are told apart by label, dash and colour, and the legend is text. The
// picture is hidden from assistive technology: the table below holds the same points, one row per
// moment and one column per series, with "not reported" where a series has no value at a moment, and
// a caption naming the series and the range. A series longer than the limit is drawn as its table
// only, with the sentence that says why. The arithmetic here is the drawing's own: where on the
// picture a point goes. No figure drawn in the table is worked out from another.

import { For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { SeriesMetric } from '../../shared/api/fire-v1.gen';
import { count, figure, moment, size } from '../../shared/format';
import { POINTS_DRAWN_AT_MOST } from './limits';

/** The picture's own geometry, in its own units. */
const WIDTH = 640;
const HEIGHT = 200;
const LEFT = 4;
const RIGHT = 4;
const TOP = 16;
const BOTTOM = 18;
/** A moment further from the one before than one step and a half is after a gap. */
const GAP_STEPS = 1.5;
const MS = 1000;
/** The dash of each series, in order: the first solid. */
const DASHES = ['', '8 4', '2 4', '12 4 2 4'];

/** What a series' figures are counted in (D-F18-7's metrics). */
export type Unit = 'percent' | 'bytes' | 'celsius' | 'watts' | 'count' | 'milliseconds' | 'tokensPerSecond';

/** The unit of a metric, from the contract's own name for it. */
export function unitOf(metric: SeriesMetric): Unit {
  switch (metric) {
    case 'cpu.busy_percent':
    case 'device.utilization_percent':
      return 'percent';
    case 'memory.available_bytes':
    case 'memory.total_bytes':
    case 'device.memory_used_bytes':
    case 'device.memory_total_bytes':
    case 'storage.models_free_bytes':
      return 'bytes';
    case 'device.temperature_celsius':
      return 'celsius';
    case 'device.power_watts':
      return 'watts';
    case 'usage.requests':
    case 'usage.completion_tokens':
      return 'count';
    case 'usage.first_byte_ms.p50':
      return 'milliseconds';
    case 'usage.generation_tps.p50':
      return 'tokensPerSecond';
  }
}

/** A value with its unit, in the page's language (F13 D-F13-16). */
export function formatted(unit: Unit, value: number): string {
  const u = words.chart.units;
  switch (unit) {
    case 'bytes':
      return size(value);
    case 'count':
      return count(value);
    case 'percent':
      return u.percent({ n: figure(value) });
    case 'celsius':
      return u.celsius({ n: figure(value) });
    case 'watts':
      return u.watts({ n: figure(value) });
    case 'milliseconds':
      return u.milliseconds({ n: figure(value) });
    case 'tokensPerSecond':
      return u.tokensPerSecond({ n: figure(value) });
  }
}

/** Whether nought is the first gridline: for counts and sizes, and nothing else (D-F14-20). */
const fromNought = (unit: Unit): boolean => unit === 'count' || unit === 'bytes';

/** One series as a chart draws it: its label, its points oldest first, and its step. */
export interface Line {
  label: string;
  points: [string, number][];
  step_s: number;
}

/** One moment of the table: when, and each series' value then, or none. */
export interface Row {
  at: string;
  values: (number | undefined)[];
}

const time = (at: string): number => new Date(at).getTime();

/**
 * The moments of every series, oldest first, each once, with each series' value there. The series
 * are each oldest first already: they are merged as they come, never sorted.
 */
export function rowsOf(lines: Line[]): Row[] {
  const next = lines.map(() => 0);
  const rows: Row[] = [];
  for (;;) {
    let earliest: string | undefined;
    lines.forEach((line, index) => {
      const point = line.points[next[index] ?? 0];
      if (point !== undefined && (earliest === undefined || time(point[0]) < time(earliest))) earliest = point[0];
    });
    if (earliest === undefined) return rows;
    const at = earliest;
    rows.push({
      at,
      values: lines.map((line, index) => {
        const point = line.points[next[index] ?? 0];
        if (point === undefined || time(point[0]) !== time(at)) return undefined;
        next[index] = (next[index] ?? 0) + 1;
        return point[1];
      })
    });
  }
}

/** The runs of a line between its gaps: a moment further than its step and a half from the one before starts a new run. */
export function runsOf(line: Line): [string, number][][] {
  const runs: [string, number][][] = [];
  let run: [string, number][] = [];
  let before: number | undefined;
  for (const point of line.points) {
    const at = time(point[0]);
    if (before !== undefined && at - before > line.step_s * MS * GAP_STEPS) {
      runs.push(run);
      run = [];
    }
    run.push(point);
    before = at;
  }
  if (run.length > 0) runs.push(run);
  return runs;
}

/** The lowest and the highest value the picture spans. */
function spanOf(lines: Line[], unit: Unit): { low: number; high: number } {
  let low: number | undefined = fromNought(unit) ? 0 : undefined;
  let high: number | undefined;
  for (const line of lines) {
    for (const [, value] of line.points) {
      if (low === undefined || value < low) low = value;
      if (high === undefined || value > high) high = value;
    }
  }
  const bottom = low ?? 0;
  const top = high ?? bottom;
  return { low: bottom, high: top > bottom ? top : bottom + 1 };
}

function Picture(props: { lines: Line[]; rows: Row[]; unit: Unit; bars: boolean }): JSX.Element {
  const first = (): number => time(props.rows[0]?.at ?? '');
  const last = (): number => time(props.rows[props.rows.length - 1]?.at ?? '');
  const span = (): { low: number; high: number } => spanOf(props.lines, props.unit);
  const x = (at: string): number => {
    const width = last() - first();
    return LEFT + (width > 0 ? ((time(at) - first()) / width) * (WIDTH - LEFT - RIGHT) : (WIDTH - LEFT - RIGHT) / 2);
  };
  /** The width each moment takes when values are drawn as bars, one per series, side by side. */
  const slot = (): number => (WIDTH - LEFT - RIGHT) / (props.rows.length > 0 ? props.rows.length : 1);
  const y = (value: number): number => TOP + (1 - (value - span().low) / (span().high - span().low)) * (HEIGHT - TOP - BOTTOM);
  const path = (run: [string, number][]): string => run.map(([at, value], index) => `${index === 0 ? 'M' : 'L'}${x(at).toFixed(1)} ${y(value).toFixed(1)}`).join(' ');
  return (
    <svg class="chart" viewBox={`0 0 ${String(WIDTH)} ${String(HEIGHT)}`} aria-hidden="true">
      <line class="grid" x1={LEFT} x2={WIDTH - RIGHT} y1={y(span().low)} y2={y(span().low)} />
      <line class="grid" x1={LEFT} x2={WIDTH - RIGHT} y1={y(span().high)} y2={y(span().high)} />
      <text class="axis" x={LEFT} y={TOP - 4}>
        {formatted(props.unit, span().high)}
      </text>
      <text class="axis" x={LEFT} y={HEIGHT - 4}>
        {formatted(props.unit, span().low)}
      </text>
      <Show when={props.bars}>
        <For each={props.rows}>
          {(row, at) => (
            <For each={row.values}>
              {(value, index) => (
                <Show when={value !== undefined}>
                  <rect
                    class={`bar series-${String(index() + 1)}`}
                    x={LEFT + (at() + index() / (props.lines.length + 1)) * slot()}
                    y={y(value ?? 0)}
                    width={slot() / (props.lines.length + 1)}
                    height={y(span().low) - y(value ?? 0)}
                  />
                </Show>
              )}
            </For>
          )}
        </For>
      </Show>
      <For each={props.bars ? [] : props.lines}>
        {(line, index) => (
          <For each={runsOf(line)}>
            {(run) =>
              run.length > 1 ? (
                <path class={`series series-${String(index() + 1)}`} d={path(run)} stroke-dasharray={DASHES[index()] ?? ''} />
              ) : (
                <circle class={`series series-${String(index() + 1)}`} cx={x(run[0]?.[0] ?? '')} cy={y(run[0]?.[1] ?? 0)} r="2" />
              )
            }
          </For>
        )}
      </For>
    </svg>
  );
}

/**
 * A chart of series of one unit, and its table. `caption` names what the series are; `range` the
 * span they cover, as the page asked for it.
 */
export function Chart(props: {
  lines: Line[];
  unit: Unit;
  caption: string;
  range: string;
  /** One bar per value, side by side at each moment, instead of lines (usage by day). */
  bars?: boolean;
  /** How a moment is written: the reader's local time unless the series' moments are days. */
  when?: (at: string) => string;
}): JSX.Element {
  const w = words.chart;
  const rows = (): Row[] => rowsOf(props.lines);
  const when = (at: string): string => (props.when === undefined ? moment(at) : props.when(at));
  const tooLong = (): boolean => props.lines.some((line) => line.points.length > POINTS_DRAWN_AT_MOST);
  return (
    <figure class="chart">
      <Show when={rows().length > 0} fallback={<p class="quiet">{w.noPoints({ what: props.caption, range: props.range })}</p>}>
        <Show when={!tooLong()} fallback={<p>{w.tooLong}</p>}>
          <Picture lines={props.lines} rows={rows()} unit={props.unit} bars={props.bars === true} />
          <ul class="plain legend">
            <For each={props.lines}>
              {(line, index) => (
                <li>
                  <svg class="key" viewBox="0 0 24 8" aria-hidden="true">
                    <line class={`series series-${String(index() + 1)}`} x1="0" x2="24" y1="4" y2="4" stroke-dasharray={DASHES[index()] ?? ''} />
                  </svg>{' '}
                  {line.label}
                </li>
              )}
            </For>
          </ul>
          <p class="quiet">{w.span({ from: when(rows()[0]?.at ?? ''), to: when(rows()[rows().length - 1]?.at ?? '') })}</p>
        </Show>
        <details class="series-table" open={tooLong()}>
          <summary>{w.table}</summary>
          <table>
          <caption>{w.caption({ what: props.caption, range: props.range })}</caption>
          <thead>
            <tr>
              <th scope="col">{w.moment}</th>
              <For each={props.lines}>{(line) => <th scope="col">{line.label}</th>}</For>
            </tr>
          </thead>
          <tbody>
            <For each={rows()}>
              {(row) => (
                <tr>
                  <th scope="row">
                    <time datetime={row.at}>{when(row.at)}</time>
                  </th>
                  <For each={row.values}>
                    {(value) => <td>{value === undefined ? <span class="quiet">{w.notReported}</span> : formatted(props.unit, value)}</td>}
                  </For>
                </tr>
              )}
            </For>
          </tbody>
          </table>
        </details>
      </Show>
    </figure>
  );
}
