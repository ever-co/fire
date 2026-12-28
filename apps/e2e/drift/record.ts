// SPDX-License-Identifier: Apache-2.0
// Records the nine sets that are flows, as their notes say they were made (spec F20, D-F20-49;
// `apps/web/fixtures/README.md`).
//
//   node drift/record-sets.ts --out <folder> [--only <set>[,<set>…]] [--jobs <n>]   (the command)
//
// Each set is written to `<folder>/<set>/` by the pages' own recorder
// (`apps/web/scripts/record-fixtures.ts --flow <set> --out <folder>`), from the pair its note
// names: the recorder's fixture of F12's path test, `fire serve` with the arguments the fixture
// gives, and the page's development server in front of it, whose forwarder the recorder asks
// through. A pause of a flow — something a person did outside the page — is answered here as the
// set's note says the person answered it: the stand-in's `prompt` file, `fire state hold` on the
// root, the other recorded profile copied over the first.
//
// The sets of one state root are recorded in their order on that root; the roots are independent,
// and `--jobs` records that many at once. `--only` records the roots that hold the sets it names:
// a set needs what was recorded before it on its root.
//
// With `--out ../web/fixtures` the committed sets themselves are recorded again; their notes are
// kept, to be brought up to date. The gate (`gate.ts`) records into a scratch folder instead.
//
// Every wait here is for something said or ended — a line, an answer, an exit — and each limit is
// the bound of such a wait.

import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { request } from 'node:http';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { REPOSITORY, startFixture, type Fixture, type Variant } from '../src/fixture.ts';
import { expired, ok, startUntilLine, type Ran, type Started } from '../src/process.ts';

const PACKAGE = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const WEB = join(REPOSITORY, 'apps', 'web');
const ADDRESS = '127.0.0.1';

/** A command of `fire` that only reads or asks, and a server's start. */
const COMMAND_BOUND = 2 * 60_000;
/** A whole setup from the command line, or a whole flow, on a shared runner. */
const FLOW_BOUND = 20 * 60_000;

/** The sets the gate records, each on the root of its group, in this order. */
export const SETS = [
  'setup-first-run',
  'setup-elevated',
  'setup-undo',
  'setup-refusals',
  'setup-rerun',
  'dash-served',
  'dash-settings',
  'dash-usage',
  'dash-refusals'
] as const;
export type SetName = (typeof SETS)[number];

/** What answers one pause of a flow: the words the pause says, and what a person did then. */
interface Answer {
  says: string;
  then: () => Promise<void> | void;
}

/** The pair of one state root: the fixture, the server, and the page's development server in front. */
interface Pair {
  readonly fixture: Fixture;
  /** A file of the fixture's folder. */
  file(...parts: string[]): string;
  /** `fire <args>` on this root, held to exit code 0. */
  fire(what: string, args: readonly string[], boundMs?: number): Promise<Ran>;
  /** The release synced from the command line, as the notes do before the server starts. */
  sync(): Promise<void>;
  /** `fire serve` with the fixture's arguments and `more`, and the development server in front of it. */
  serve(more?: readonly string[]): Promise<void>;
  /** `fire state hold` on this root, once it holds the lock. */
  hold(seconds: number): Promise<Started>;
  /** What the person answers the system's prompt, through the stand-in. */
  answerPrompt(answer: 'approve' | 'decline'): void;
  /** Access without a key turned on, and `count` chat requests sent to the endpoint with none. */
  sendRequests(count: number): Promise<void>;
  /** One flow recorded into its set, its pauses answered in order. */
  record(set: SetName, answers?: readonly Answer[]): Promise<void>;
}

interface Group {
  name: string;
  sets: readonly SetName[];
  variant: Variant;
  record(pair: Pair): Promise<void>;
}

/**
 * The roots, and on each the sets in the order their notes give (`apps/web/fixtures/<set>/NOTE.md`).
 *
 * Every root that carries a run out has the stand-in engine generating (`FIRE_RECORD_GENERATES=1`): a stream of
 * tokens two milliseconds apart always has a time to measure. Without it the stand-in answers three tokens at once,
 * and whether the benchmark then has a generation figure or says `TOO_SHORT` is decided by how busy the machine
 * was that millisecond — two recordings of one flow would differ there (spec F20, D-F20-54).
 */
const GROUPS: readonly Group[] = [
  {
    // A new root, nothing synced: the page does everything.
    name: 'first-run',
    sets: ['setup-first-run'],
    variant: {},
    async record(pair) {
      await pair.serve();
      await pair.record('setup-first-run');
    }
  },
  {
    // The elevated release, synced from the command line; then the root the first flow leaves is undone.
    name: 'elevated',
    sets: ['setup-elevated', 'setup-undo'],
    variant: { elevated: true, generates: true },
    async record(pair) {
      await pair.sync();
      await pair.serve();
      await pair.record('setup-elevated', [{ says: 'Approve the stand-in helper', then: () => pair.answerPrompt('approve') }]);
      await pair.record('setup-undo');
    }
  },
  {
    // The elevated release on a new root, every download slow enough to be cancelled in.
    name: 'refusals',
    sets: ['setup-refusals'],
    variant: { elevated: true, generates: true },
    async record(pair) {
      await pair.sync();
      await pair.serve(['--download-rate', String(pair.fixture.rate)]);
      let holding: Started | undefined;
      await pair.record('setup-refusals', [
        {
          says: 'Run `fire state hold',
          then: async () => {
            holding = await pair.hold(30);
          }
        },
        {
          says: 'Let `fire state hold` end',
          then: async () => {
            await holding?.ended(COMMAND_BOUND);
          }
        },
        { says: 'Tell the stand-in helper to decline', then: () => pair.answerPrompt('decline') }
      ]);
    }
  },
  {
    // A root set up from the command line, and the other recorded machine swapped in during the flow.
    name: 'rerun',
    sets: ['setup-rerun'],
    variant: { generates: true },
    async record(pair) {
      await pair.sync();
      await pair.fire(
        'fire setup',
        [
          'setup',
          '--intent',
          'balanced',
          '--yes',
          '--consent',
          pair.fixture.consent,
          '--brain',
          'none',
          '--profile',
          pair.file('profile.json'),
          '--artifact-source',
          pair.file('source'),
          '--os-standin',
          pair.file('os')
        ],
        FLOW_BOUND
      );
      await pair.serve();
      await pair.record('setup-rerun', [
        { says: 'Swap another recorded profile in', then: () => copyFileSync(pair.file('profile-another.json'), pair.file('profile.json')) }
      ]);
    }
  },
  {
    // The dashboard's sets, in their order on one root, the stand-in engine generating.
    name: 'dash',
    sets: ['dash-served', 'dash-settings', 'dash-usage', 'dash-refusals'],
    variant: { generates: true },
    async record(pair) {
      await pair.sync();
      await pair.serve(['--log-requests']);
      await pair.record('dash-served');
      await pair.record('dash-settings');
      await pair.sendRequests(6);
      await pair.record('dash-usage');
      await pair.record('dash-refusals');
    }
  }
];

/** Where the pairs' scratch folders are made: the runner's temporary folder, or this package's `.state`. */
function scratch(): string {
  const temporary = process.env['RUNNER_TEMP'];
  return temporary === undefined || temporary === '' ? join(PACKAGE, '.state', 'drift') : join(temporary, 'fire-e2e-drift');
}

/** A port of the loopback address that nothing listens on now. */
async function freePort(): Promise<number> {
  const probe = createServer();
  probe.listen(0, ADDRESS);
  await once(probe, 'listening');
  const address = probe.address();
  probe.close();
  await once(probe, 'close');
  if (address === null || typeof address === 'string') throw new Error('the system gave no port');
  return address.port;
}

/** One request to the loopback address, with exactly the headers given. */
function answerOf(port: number, method: string, path: string, headers: Record<string, string>, body?: Buffer): Promise<{ status: number; text: string }> {
  return new Promise((done, failed) => {
    const outgoing = request({ host: ADDRESS, port, method, path, agent: false, headers });
    outgoing.on('error', failed);
    outgoing.on('response', (incoming) => {
      const chunks: Buffer[] = [];
      incoming.on('data', (chunk: Buffer) => chunks.push(chunk));
      incoming.on('error', failed);
      incoming.on('end', () => done({ status: incoming.statusCode ?? 0, text: Buffer.concat(chunks).toString('utf8') }));
    });
    outgoing.end(body);
  });
}

/** Says a line of a set's recording, under the set's name. */
function say(set: string, line: string): void {
  process.stdout.write(`[${set}] ${line}\n`);
}

/**
 * The pages' recorder, run for one flow: its lines are passed on, each pause is answered once the
 * recorder has said it, and its end is held to exit code 0 with every answer used.
 */
async function recordFlow(set: SetName, through: number, out: string, answers: readonly Answer[]): Promise<void> {
  const child = spawn(process.execPath, [join(WEB, 'scripts', 'record-fixtures.ts'), '--flow', set, '--through', String(through), '--out', out], {
    cwd: WEB,
    stdio: ['pipe', 'pipe', 'pipe'],
    windowsHide: true
  });
  let printed = '';
  let rest = '';
  let answered = 0;
  // The answers follow one another: a pause is acted on before the next line is read.
  let acting: Promise<void> = Promise.resolve();
  const failed = new Promise<never>((_, reject) => {
    child.on('error', (error) => reject(new Error(`the recorder could not be started for ${set}: ${error.message}`)));
    const read = (line: string): void => {
      say(set, line);
      const next = answers[answered];
      if (next === undefined || !line.includes(next.says)) return;
      answered += 1;
      acting = acting
        .then(() => next.then())
        .then(() => {
          child.stdin.write('\n');
        })
        .catch((error: unknown) => {
          reject(error instanceof Error ? error : new Error(String(error)));
        });
    };
    child.stdout.on('data', (chunk: Buffer) => {
      const text = chunk.toString('utf8');
      printed += text;
      const lines = (rest + text).split(/\r?\n/);
      rest = lines.pop() ?? '';
      for (const line of lines) read(line);
    });
    child.stderr.on('data', (chunk: Buffer) => (printed += chunk.toString('utf8')));
  });
  const closed = once(child, 'close').then(([code]) => code as number | null);
  try {
    const code = await Promise.race([closed, failed, expired(`the recorder to record ${set}`, FLOW_BOUND, () => printed)]);
    await acting;
    if (code !== 0) throw new Error(`the recorder ended with ${String(code)} for ${set}:\n${printed}`);
    if (answered !== answers.length) throw new Error(`${set}: the flow paused ${String(answered)} times, and its note answers ${String(answers.length)} pauses`);
  } finally {
    if (child.exitCode === null && child.signalCode === null) child.kill();
  }
}

/** Starts the pair of one group, records its sets, and ends everything it started. */
async function recordGroup(group: Group, out: string): Promise<void> {
  const work = join(scratch(), group.name);
  rmSync(work, { recursive: true, force: true });
  mkdirSync(work, { recursive: true });
  const folder = join(work, 'fixture');
  const held = await startFixture(folder, group.variant);
  const fixture = held.fixture;
  let server: Started | undefined;
  let forwarder: Started | undefined;
  let through: number | undefined;
  /** What a flow's pause started beside the pair: ended with it, whether or not the flow got to its end. */
  const beside: Started[] = [];

  const fire = (what: string, args: readonly string[], boundMs = COMMAND_BOUND): Promise<Ran> =>
    ok(what, fixture.binary, [...args, '--state-dir', fixture.state], boundMs, { cwd: work });
  const forwarded = (): number => {
    if (through === undefined) throw new Error(`${group.name}: no server is running`);
    return through;
  };

  const pair: Pair = {
    fixture,
    file: (...parts) => join(folder, ...parts),
    fire,
    async sync() {
      await fire('fire kb sync', ['kb', 'sync', '--kb-source', join(folder, 'bundle'), '--kb-keys', join(folder, 'keys')]);
    },
    async serve(more = []) {
      const begun = await startUntilLine(
        'fire serve to say it listens',
        fixture.binary,
        [...fixture.serve, ...more, '--port', '0', '--json'],
        (line) => line.startsWith('{') && line.includes('"listening"'),
        COMMAND_BOUND,
        { cwd: work }
      );
      server = begun.started;
      const serving = JSON.parse(begun.line) as { listening: boolean; port: number };
      if (!serving.listening) throw new Error(`fire serve did not say it listens: ${begun.line}`);
      // The page's development server, on a port of its own, its forwarder told this root and this Fire.
      const port = await freePort();
      const vite = join(dirname(createRequire(pathToFileURL(join(WEB, 'package.json'))).resolve('vite/package.json')), 'bin', 'vite.js');
      const front = await startUntilLine(
        'the page’s development server to say where it listens',
        process.execPath,
        [vite],
        (line) => line.includes(`http://${ADDRESS}:${String(port)}/`),
        COMMAND_BOUND,
        {
          cwd: WEB,
          env: {
            ...process.env,
            NO_COLOR: '1',
            FIRE_STATE_DIR: fixture.state,
            FIRE_WEB_API_PORT: String(serving.port),
            FIRE_WEB_PORT: String(port),
            // Parallel groups run the same project. Each needs its own Vite cache and server lock.
            FIRE_E2E_VITE_CACHE_DIR: resolve(work, 'vite-cache')
          }
        }
      );
      forwarder = front.started;
      through = port;
    },
    async hold(seconds) {
      const begun = await startUntilLine(
        'fire state hold to say it holds the lock',
        fixture.binary,
        ['state', 'hold', '--seconds', String(seconds), '--json', '--state-dir', fixture.state],
        (line) => line.includes('"holding"'),
        COMMAND_BOUND,
        { cwd: work }
      );
      beside.push(begun.started);
      return begun.started;
    },
    answerPrompt(answer) {
      writeFileSync(join(folder, 'os', 'prompt'), answer);
    },
    async sendRequests(count) {
      const port = forwarded();
      // An answer is waited for within the bound of a command: an endpoint that takes a request and says nothing fails here.
      const ask = (to: number, method: string, path: string, headers: Record<string, string>, body?: Buffer): Promise<{ status: number; text: string }> =>
        Promise.race([answerOf(to, method, path, headers, body), expired(`${method} ${path} to be answered`, COMMAND_BOUND, () => '')]);
      const own = { host: `${ADDRESS}:${String(port)}`, accept: 'application/json' };
      // Through the forwarder, as the development server's own page sends a command (F13 D-F13-31).
      const change = Buffer.from(JSON.stringify({ keyless_loopback: true }));
      const changed = await ask(
        port,
        'POST',
        '/fire/v1/settings',
        { ...own, origin: `http://${ADDRESS}:${String(port)}`, 'content-type': 'application/json', 'content-length': String(change.length) },
        change
      );
      if (changed.status !== 200) throw new Error(`access without a key was not turned on (${String(changed.status)}): ${changed.text}`);
      const status = JSON.parse((await ask(port, 'GET', '/fire/v1/status', own)).text) as { endpoint?: { base_url?: string; models?: { model: string }[] } | null };
      const base = status.endpoint?.base_url;
      const model = status.endpoint?.models?.[0]?.model;
      if (base === undefined || model === undefined) throw new Error('the status names no endpoint and model to send the requests to');
      const to = new URL(`${base}/chat/completions`);
      const body = Buffer.from(JSON.stringify({ model, messages: [{ role: 'user', content: 'Hello' }] }));
      for (let sent = 0; sent < count; sent += 1) {
        const answer = await ask(Number(to.port), 'POST', to.pathname, { host: to.host, 'content-type': 'application/json', 'content-length': String(body.length) }, body);
        if (answer.status !== 200) throw new Error(`a request to the endpoint without a key was answered ${String(answer.status)}: ${answer.text}`);
      }
      say(group.name, `${String(count)} requests sent to the endpoint without a key`);
    },
    record: (set, answers = []) => recordFlow(set, forwarded(), out, answers)
  };

  try {
    await group.record(pair);
  } finally {
    await forwarder?.end();
    // As a person stops it: the server ends in order, its engines first. If it does not answer,
    // the process started here is ended by its handle.
    if (server !== undefined) {
      const asked = await fire('fire stop', ['stop']).catch(() => undefined);
      if (asked === undefined) await server.end();
      else await server.ended(COMMAND_BOUND).catch(() => server?.end());
    }
    for (const started of beside) await started.end();
    await held.stop();
    try {
      rmSync(work, { recursive: true, force: true });
    } catch (error) {
      // A folder that cannot be removed is said, and does not stand in for what went wrong before it.
      say(group.name, `the scratch folder ${work} was not removed: ${error instanceof Error ? error.message : String(error)}`);
    }
  }
}

/** Records the sets named — every one when none is — into `out`, `jobs` roots at a time. */
export async function recordSets(out: string, only: readonly string[] = [], jobs = 1): Promise<SetName[]> {
  for (const name of only) if (!(SETS as readonly string[]).includes(name)) throw new Error(`${name} is not a set that is a flow: ${SETS.join(', ')}`);
  const wanted = GROUPS.filter((group) => only.length === 0 || group.sets.some((set) => only.includes(set)));
  mkdirSync(out, { recursive: true });
  const waiting = [...wanted];
  // A root that fails ends what it started; the roots being recorded beside it are let end theirs,
  // and no further root is begun. Only then is the first failure handed on: nothing is left running.
  const failures: unknown[] = [];
  const worker = async (): Promise<void> => {
    for (let group = waiting.shift(); group !== undefined; group = waiting.shift()) {
      try {
        await recordGroup(group, out);
      } catch (error) {
        failures.push(error);
        waiting.length = 0;
      }
    }
  };
  await Promise.all(Array.from({ length: Math.max(1, Math.min(jobs, wanted.length)) }, worker));
  if (failures.length > 0) throw failures[0];
  return wanted.flatMap((group) => [...group.sets]);
}
