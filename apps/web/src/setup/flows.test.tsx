// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The flows of a whole setup, replayed (spec F13, D-F13-52, D-F13-53, A-F13-31): one test per set
// the recorder records (`scripts/flows.ts`). Each loads the page over its set through the replay,
// clicks through as a person would as the set grows, and ends with nothing asked that the
// recording lacks and no command sent that differs from the recorded one.
//
// A set is either recorded or owed, never both and never neither: recording one means taking it
// off `OWED`, and then its test runs.

import { existsSync, readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { FLOWS } from '../../scripts/flows.ts';
import { words } from '../i18n/locale';
import { NOT_OF_A_SETUP } from '../shared/api/events';
import { draw, read } from '../test/dom';
import { replayFlow } from '../test/replay';
import { settled } from '../test/wait';
import { SetupView } from './SetupView';

const FIXTURES = `${resolve(dirname(fileURLToPath(import.meta.url)), '../../fixtures')}/`;

/** The sets still to be recorded, from F12's path test on the stand-in: none. */
const OWED: string[] = [];

const recorded = Object.keys(FLOWS).filter((set) => existsSync(`${FIXTURES}${set}/recording.json`));

describe('the sets of a whole setup', () => {
  it('are each recorded or owed, never both and never neither', () => {
    expect([...recorded, ...OWED].sort()).toEqual(Object.keys(FLOWS).sort());
    expect(recorded.filter((set) => OWED.includes(set))).toEqual([]);
  });

  it.each(recorded.map((set) => [set]))('%s: the page loads over it and asks for nothing it lacks', async (set) => {
    const flow = replayFlow(set);
    const root = draw(() => <SetupView fetch={flow.fetch} />);
    await settled(() => expect(root.querySelector('#step-heading')).not.toBeNull());
    await settled(() => expect(read(root.querySelector('main'))).not.toContain('Reading…'));
    expect(flow.problems).toEqual([]);
  });

  it('lists what a setup did, and not the documents and readings Fire sends the dashboard on the same stream (D-F13-103)', async () => {
    // Of `setup-elevated`'s recorded stream: `hello`, and every event that is not a setup's — a `status` at the least,
    // since the flow carries a run out — each as Fire wrote it.
    const set = 'setup-elevated';
    const blocks = readFileSync(`${FIXTURES}${set}/events.txt`, 'utf8').split('\n\n');
    const named = (block: string): string => /^event: (.*)$/m.exec(block)?.[1] ?? '';
    const theirs = blocks.filter((block) => NOT_OF_A_SETUP.includes(named(block)));
    expect(theirs.map(named)).toContain('status');
    const sent = [blocks.find((block) => named(block) === 'hello') ?? '', ...theirs].map((block) => `${block}\n\n`).join('');

    const flow = replayFlow(set);
    const fetch: typeof flow.fetch = (input, init) => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
      if (!path.endsWith('/fire/v1/events')) return flow.fetch(input, init);
      // The stream stays open after them, as Fire's does.
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode(sent));
        }
      });
      return Promise.resolve(new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } }));
    };
    const root = draw(() => <SetupView fetch={fetch} />);
    await settled(() => expect(read(root)).toContain(`${words.stream.lifetime} `));
    // They all arrived with `hello`, and the list says that nothing has: none is shown as an event the page does not know.
    expect(read(root)).toContain(words.stream.noEvents);
    expect(read(root)).not.toContain(words.stream.unknownEvent);
  });
});
