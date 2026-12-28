// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// GPU and system (spec F14, D-F14-13), over what a real `fire serve` sent in `dash-usage`
// and the `sample` events it sent in `dash-served`: each graphics processor is named as its series are
// keyed; a `sample` event grows the live charts and makes no request; the three ranges read three
// documents each, by the server's own step; and every page of that served configuration, every part
// drawn, keeps the structural accessibility rules (A-F14-16).

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { board as words, common } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import type { MachineProfile, Sample, SeriesDocument } from '../shared/api/fire-v1.gen';
import { structuralProblems } from '../test/a11y';
import { all, draw, read } from '../test/dom';
import { document as recorded, folder, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { PAGES } from './board';
import { Dashboard } from './Dashboard';

const SET = 'dash-usage';
const MINUTE_MS = 60_000;
const DAY_MS = 24 * 60 * MINUTE_MS;

/** The recorded series a request names: by metric, device and the span between `from` and `to`. */
function seriesFor(url: URL, devices: string[]): string {
  const metric = url.searchParams.get('metric') ?? '';
  const span = new Date(url.searchParams.get('to') ?? '').getTime() - new Date(url.searchParams.get('from') ?? '').getTime();
  const range = span <= 15 * MINUTE_MS ? 'live' : span <= DAY_MS ? 'day' : 'month';
  const device = url.searchParams.get('device');
  const model = url.searchParams.get('model');
  if (device !== null) return `series-${range}-${metric}-gpu${String(devices.indexOf(device) + 1)}`;
  if (model !== null) return `series-${range}-${metric}-1`;
  return `series-${range}-${metric}`;
}

/** The recorded Fire, each series answered by what was recorded for it, and the stream fed by the test. */
function recordedFire(): { fetch: Fetch; asked: URL[]; push: (chunk: string) => void } {
  const machine = recorded<MachineProfile>(SET, 'machine');
  const devices = machine.gpus.map((gpu) => gpu.id);
  const plain = replay(SET);
  const asked: URL[] = [];
  const encoder = new TextEncoder();
  let push: (chunk: string) => void = () => undefined;
  const fetch: Fetch = (input, init) => {
    const url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url, 'http://127.0.0.1');
    asked.push(url);
    if (url.pathname === '/fire/v1/events') {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          push = (chunk) => controller.enqueue(encoder.encode(chunk));
          push('event: hello\ndata: {"api_version":"v1","heartbeat_s":15,"lifetime_s":900}\n\n');
        }
      });
      return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    }
    if (url.pathname === '/fire/v1/telemetry/series') return Promise.resolve(response(SET, seriesFor(url, devices)));
    if (url.pathname === '/fire/v1/machine') return Promise.resolve(response(SET, 'machine'));
    return plain(input, init);
  };
  return { fetch, asked, push: (chunk) => push(chunk) };
}

const seriesAsked = (asked: URL[]): URL[] => asked.filter((url) => url.pathname === '/fire/v1/telemetry/series');
const chartOf = (root: HTMLElement, caption: string): HTMLElement | undefined =>
  all(root, 'figure.chart').find((one) => read(one.querySelector('caption')).startsWith(caption) || read(one).startsWith(caption)) as HTMLElement | undefined;

describe('GPU and system (D-F14-13)', () => {
  it('each_device_is_named_as_the_series_names_it', async () => {
    const { fetch, asked } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="system" onSetup={() => undefined} />);
    const machine = recorded<MachineProfile>(SET, 'machine');
    expect(machine.gpus.length).toBeGreaterThan(0);
    await settled(() => expect(all(root, '.series-part h3')).toHaveLength(1 + machine.gpus.length));
    const headings = all(root, '.series-part h3').map((one) => read(one));
    machine.gpus.forEach((gpu, index) => {
      expect(headings[index + 1]).toContain(gpu.id);
      // The series of that device are asked for, and keyed, by the same id.
      const ofDevice = seriesAsked(asked).filter((url) => url.searchParams.get('device') === gpu.id);
      expect(ofDevice.map((url) => url.searchParams.get('metric'))).toEqual([
        'device.utilization_percent',
        'device.memory_used_bytes',
        'device.memory_total_bytes',
        'device.temperature_celsius',
        'device.power_watts'
      ]);
      expect(recorded<SeriesDocument>(SET, `series-live-device.utilization_percent-gpu${String(index + 1)}`).key).toBe(gpu.id);
    });
  });

  it('a_sample_event_extends_the_live_chart_and_makes_no_request', async () => {
    const { fetch, asked, push } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="system" onSetup={() => undefined} />);
    const busy = recorded<SeriesDocument>(SET, 'series-live-cpu.busy_percent');
    const cpu = (): HTMLElement | undefined => chartOf(root, words.system.cpu);
    await settled(() => expect(all(cpu() ?? root, 'tbody tr')).toHaveLength(busy.points.length));
    const before = asked.length;
    // A sample with readings, from the stream that was recorded for its samples: the first sample of a stream, and
    // any sample of a machine too busy to be read, holds none (`fixtures/dash-stream/NOTE.md`).
    const sample = readFileSync(`${folder('dash-stream')}events.txt`, 'utf8')
      .split('\n\n')
      .find((block) => block.includes('event: sample') && block.includes('"cpu"'));
    expect(sample).toBeDefined();
    push(`${sample ?? ''}\n\n`);
    await settled(() => expect(all(cpu() ?? root, 'tbody tr')).toHaveLength(busy.points.length + 1));
    const data = JSON.parse((sample ?? '').split('\n').find((line) => line.startsWith('data: '))?.slice('data: '.length) ?? '{}') as Sample;
    const last = all(cpu() ?? root, 'tbody tr').at(-1);
    expect(last?.querySelector('time')?.getAttribute('datetime')).toBe(data.at);
    expect(asked.length).toBe(before);
  });

  it('the_three_ranges_read_three_documents', async () => {
    const { fetch, asked } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="system" onSetup={() => undefined} />);
    const cpuAsked = (): URL[] => seriesAsked(asked).filter((url) => url.searchParams.get('metric') === 'cpu.busy_percent');
    await settled(() => expect(cpuAsked()).toHaveLength(1));
    for (const [range, name] of [
      ['day', 'series-day-cpu.busy_percent'],
      ['month', 'series-month-cpu.busy_percent']
    ] as const) {
      all(root, 'button')
        .find((one) => read(one) === words.system.ranges[range])
        ?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      const document = recorded<SeriesDocument>(SET, name);
      await settled(() => expect(all(chartOf(root, words.system.cpu) ?? root, 'tbody tr')).toHaveLength(document.points.length));
      expect(read(chartOf(root, words.system.cpu)?.querySelector('caption'))).toContain(words.system.ranges[range]);
    }
    const spans = cpuAsked().map((url) => new Date(url.searchParams.get('to') ?? '').getTime() - new Date(url.searchParams.get('from') ?? '').getTime());
    expect(spans).toEqual([15 * MINUTE_MS, DAY_MS, 30 * DAY_MS]);
  });
});

describe('every page of a served configuration (A-F14-16)', () => {
  it('keeps the structural accessibility rules, with every part this Fire serves drawn', async () => {
    const { fetch } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} onSetup={() => undefined} />);
    await settled(() => expect(all(root, 'nav button').some((one) => read(one) === words.pages.system)).toBe(true));
    for (const page of PAGES) {
      all(root, 'nav button')
        .find((one) => read(one) === words.pages[page])
        ?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      await settled(() => expect(document.activeElement?.id).toBe('page-heading'));
      await settled(() => expect(read(root.querySelector('main'))).not.toContain(common.reading));
      // Every part of a page this Fire serves is drawn: none says it is not served but the benchmark's start.
      const notServed = Object.entries(words.notServed)
        .filter(([feature]) => feature !== 'benchmarks_write' && feature !== 'at_sign_in' && feature !== 'alerts')
        .map(([, sentence]) => sentence);
      for (const sentence of notServed) expect(read(root.querySelector('main')), `${page}: ${sentence}`).not.toContain(sentence);
      expect(structuralProblems(root), page).toEqual([]);
    }
  });
});
