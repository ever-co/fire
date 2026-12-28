// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// Usage and the benchmark records drawn live (spec F14, D-F14-14, D-F14-15; A-F14-10, A-F14-11 in
// part), over what a real `fire serve` sent in `dash-usage` and `dash-served`: every day and model in
// the document's order with each figure as written, a count no engine stated drawn as not counted,
// the page saying once that it keeps no content; every benchmark record in the document's order; and
// what each model holds read again when, and only when, an event says an instance changed.

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { board as words } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import type { Benchmarks, UsageDocument } from '../shared/api/fire-v1.gen';
import { all, draw, read } from '../test/dom';
import { document as recorded, folder, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { Dashboard } from './Dashboard';

const w = words.usage;

describe('usage (D-F14-14)', () => {
  it('every_day_and_model_in_the_document_s_order', async () => {
    const root = draw(() => <Dashboard fetch={replay('dash-usage')} page="usage" onSetup={() => undefined} />);
    const usage = recorded<UsageDocument>('dash-usage', 'board.usage');
    expect(usage.days.length).toBeGreaterThan(0);
    await settled(() => expect(all(root, '.usage-days > li')).toHaveLength(usage.days.length));
    const drawn = all(root, '.usage-days > li').map((one) => read(one));
    usage.days.forEach((day, index) => {
      const row = drawn[index] ?? '';
      expect(row).toContain(day.date);
      expect(row).toContain(day.model);
      expect(row).toContain(`${w.requests} ${String(day.requests)}`);
      expect(row).toContain(`${w.errors} ${String(day.errors)}`);
      if (day.ttft_ms !== undefined && day.ttft_ms !== null) expect(row).toContain(`${w.p50} ${String(day.ttft_ms.p50)}`);
      if (day.tg_tps !== undefined && day.tg_tps !== null) expect(row).toContain(`${w.p50} ${String(day.tg_tps.p50)}`);
    });
  });

  it('an_absent_count_is_not_counted', async () => {
    const root = draw(() => <Dashboard fetch={replay('dash-usage')} page="usage" onSetup={() => undefined} />);
    const usage = recorded<UsageDocument>('dash-usage', 'board.usage');
    await settled(() => expect(all(root, '.usage-days > li')).toHaveLength(usage.days.length));
    const drawn = all(root, '.usage-days > li').map((one) => read(one));
    usage.days.forEach((day, index) => {
      for (const [label, value] of [
        [w.promptTokens, day.prompt_tokens],
        [w.completionTokens, day.completion_tokens]
      ] as const) {
        expect(drawn[index]).toContain(value === undefined || value === null ? `${label} ${w.notCounted}` : `${label} ${String(value)}`);
      }
    });
  });

  it('the_page_says_it_keeps_no_content, once, and an empty document says no request came', async () => {
    const root = draw(() => <Dashboard fetch={replay('dash-served')} page="usage" onSetup={() => undefined} />);
    const usage = recorded<UsageDocument>('dash-served', 'board.usage');
    expect(usage.days).toEqual([]);
    await settled(() => expect(read(root.querySelector('main'))).toContain(w.none));
    expect(read(root.querySelector('main')).split(w.content)).toHaveLength(2);
    expect(read(root.querySelector('main'))).toContain(w.kept({ days: String(usage.kept_days) }));
  });
});

describe('benchmark records (D-F14-15)', () => {
  it('every record in the document’s order, and how many the file holds', async () => {
    const root = draw(() => <Dashboard fetch={replay('dash-served')} page="benchmarks" onSetup={() => undefined} />);
    const benchmarks = recorded<Benchmarks>('dash-served', 'board.benchmarks');
    expect(benchmarks.records.length).toBeGreaterThan(0);
    const main = (): string => read(root.querySelector('main'));
    await settled(() => expect(main()).toContain(words.benchmarks.total({ n: String(benchmarks.total) })));
    const drawn = all(root, 'table.bench tbody tr').map((one) => read(one));
    expect(drawn).toHaveLength(benchmarks.records.length);
    benchmarks.records.forEach((record, index) => expect(drawn[index]).toContain(record.record_id));
    expect(main()).toContain(words.notServed.benchmarks_write);
  });
});

describe('what each model holds, live (D-F14-7)', () => {
  it('a services event makes the Models page read the residency again, and nothing else does', async () => {
    const set = 'dash-served';
    const blocks = readFileSync(`${folder(set)}events.txt`, 'utf8').split('\n\n');
    const hello = blocks.find((block) => block.includes('event: hello')) ?? '';
    const services = blocks.find((block) => block.includes('event: services')) ?? '';
    expect(services).not.toBe('');
    const encoder = new TextEncoder();
    let push: ((chunk: string) => void) | undefined;
    const answers = ['residency-unloaded', 'residency-loaded'];
    const asked: string[] = [];
    const plain = replay(set);
    const fetch: Fetch = (input, init) => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
      asked.push(path);
      if (path === '/fire/v1/events') {
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(encoder.encode(`${hello}\n\n`));
            push = (chunk) => controller.enqueue(encoder.encode(chunk));
          }
        });
        return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
      }
      if (path === '/fire/v1/residency') return Promise.resolve(response(set, answers.shift() ?? 'residency-loaded'));
      return plain(input, init);
    };
    const root = draw(() => <Dashboard fetch={fetch} page="models" onSetup={() => undefined} />);
    const acts = (): string[] => all(root, 'main button').filter((one) => one.closest('dialog') === null).map((one) => read(one));
    await settled(() => expect(acts()).toContain(words.acts.load));
    expect(asked.filter((path) => path === '/fire/v1/residency')).toHaveLength(1);
    push?.(`${services}\n\n`);
    await settled(() => expect(acts()).toContain(words.acts.unload));
    expect(asked.filter((path) => path === '/fire/v1/residency')).toHaveLength(2);
  });
});
