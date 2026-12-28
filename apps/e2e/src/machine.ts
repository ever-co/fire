// SPDX-License-Identifier: Apache-2.0
// The machine a worker of the suite starts (spec F20, D-F20-46).
//
// It is the pair the exit demos were run on (F13 D-F13-54, F14 D-F14-24), started the way their
// notes say:
//
//   1. the recorder's fixture of F12's path test — a new state root, the development release and
//      its key, the artifacts, the recorded machine and another one, and the folder that stands in
//      for the operating system — which also holds the listener the stand-in engines report to;
//   2. `fire serve --port 0 --json` with the arguments the fixture gives;
//   3. `fire open --no-browser --json`, for the address a browser opens the page at.
//
// Nothing here is the machine the suite runs on: the engine is the stand-in engine, the
// administrator's prompt and the restart are the stand-in's, and every file is under one scratch
// folder that is removed when the worker ends. The launch address is handed to the browser and is
// never printed.

import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { startFixture } from './fixture.ts';
import { fireSide } from './fire-side.ts';
import { ok, run, startUntilLine, type Ran, type Started } from './process.ts';

const PACKAGE = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/** A command of `fire` that only reads or asks. */
const COMMAND_BOUND = 2 * 60_000;

/** What `fire serve --json` prints once it listens (`ServeReport`), as far as the suite reads it. */
interface Serving {
  listening: boolean;
  port: number;
  base_url: string;
}

export interface Machine {
  /** The fixture's folder: the release, the artifacts, the profiles, the stand-in's folder. */
  readonly folder: string;
  /** The state root. */
  readonly state: string;
  /** The control plane of the server running now: `http://127.0.0.1:<port>/fire/v1`. */
  baseUrl(): string;
  /** An address that opens Fire's own page with a session, once, for one minute. Never log it. */
  launch(): Promise<string>;
  /** `fire <args>` on this machine's state root, run to its end. */
  fire(what: string, args: readonly string[]): Promise<Ran>;
  /** What the person answers the system's prompt, through the stand-in. */
  answerPrompt(answer: 'approve' | 'decline'): void;
  /** The boot of the stand-in's computer: another one after each restart the helper carried out. */
  boot(): string;
  /**
   * The hardware changes (F12 D-F12-82): the server is stopped as `fire stop` stops it, and started
   * again on the other recorded machine.
   */
  changeHardware(): Promise<void>;
  /** Fire's side, for a test that failed: the status, the run and its journal, the server's last lines — bounded, with no credential (`fire-side.ts`). */
  fireSide(): Promise<string>;
  /** Stops the server and the fixture, and removes the scratch folder. */
  stop(): Promise<void>;
}

/** Where the machines' scratch folders are made: the runner's temporary folder, or this package's `.state`. */
function scratch(): string {
  const temporary = process.env['RUNNER_TEMP'];
  return temporary === undefined || temporary === '' ? join(PACKAGE, '.state') : join(temporary, 'fire-e2e');
}

export async function startMachine(name: string): Promise<Machine> {
  const work = join(scratch(), name);
  rmSync(work, { recursive: true, force: true });
  mkdirSync(work, { recursive: true });
  const folder = join(work, 'fixture');

  // 1. The fixture. It says FIXTURE once every file is written, and then holds the listener the
  //    stand-in engines report to until a file named `stop` appears in its folder.
  //    The elevated variant, for the plan that needs an administrator and a restart; the stand-in
  //    engine generating, so that the benchmark has a figure for generation (F13 D-F13-96).
  const held = await startFixture(folder, { elevated: true, generates: true });
  const fixture = held.fixture;

  let server: Started | undefined;
  let serving: Serving | undefined;
  const fire = (what: string, args: readonly string[]): Promise<Ran> =>
    run(what, fixture.binary, [...args, '--state-dir', fixture.state], COMMAND_BOUND, { cwd: work });

  // 2. The server, with the arguments the fixture gives and a port of the system's choosing.
  const serve = async (profile?: string): Promise<void> => {
    const args = [...fixture.serve];
    if (profile !== undefined) {
      const at = args.indexOf('--profile');
      if (at === -1) throw new Error('the fixture’s arguments name no --profile');
      args[at + 1] = profile;
    }
    const begun = await startUntilLine(
      'fire serve to say it listens',
      fixture.binary,
      [...args, '--port', '0', '--json'],
      (line) => line.startsWith('{') && line.includes('"listening"'),
      COMMAND_BOUND,
      { cwd: work }
    );
    server = begun.started;
    serving = JSON.parse(begun.line) as Serving;
    if (!serving.listening) throw new Error(`fire serve did not say it listens: ${begun.line}`);
  };
  const stopServer = async (): Promise<void> => {
    const running = server;
    if (running === undefined) return;
    server = undefined;
    serving = undefined;
    // As a person stops it: the server ends in order, its engines first. If it does not answer,
    // the process this fixture started is ended by its handle.
    const asked = await fire('fire stop', ['stop']).catch(() => undefined);
    if (asked === undefined || asked.code !== 0) await running.end();
    else await running.ended(COMMAND_BOUND);
  };

  try {
    await serve();
  } catch (error) {
    await held.stop();
    throw error;
  }

  return {
    folder,
    state: fixture.state,
    baseUrl() {
      if (serving === undefined) throw new Error('no server is running on this machine');
      return serving.base_url;
    },
    async launch() {
      if (serving === undefined) throw new Error('no server is running on this machine');
      // 3. The address is read from the command's document and handed on; it is not kept or printed.
      const opened = await ok('fire open --no-browser', fixture.binary, ['open', '--no-browser', '--json', '--port', String(serving.port), '--state-dir', fixture.state], COMMAND_BOUND, {
        cwd: work
      });
      const address = (JSON.parse(opened.stdout.split(/\r?\n/)[0] ?? '{}') as { address?: string }).address;
      if (address === undefined) throw new Error('fire open --no-browser --json gave no address');
      return address;
    },
    fire,
    answerPrompt(answer) {
      writeFileSync(join(folder, 'os', 'prompt'), answer);
    },
    boot() {
      // The stand-in keeps its boot in a file, and has none until its first restart.
      const file = join(folder, 'os', 'boot');
      return existsSync(file) ? readFileSync(file, 'utf8').trim() : '';
    },
    async changeHardware() {
      await stopServer();
      // The other recorded machine, under a name of its own so the first stays what it was.
      const another = join(folder, 'profile-now.json');
      copyFileSync(join(folder, 'profile-another.json'), another);
      await serve(another);
    },
    fireSide() {
      return fireSide({
        base: serving?.base_url,
        token: () => readFileSync(join(fixture.state, 'admin.token'), 'utf8').trim(),
        printed: server?.printed() ?? ''
      });
    },
    async stop() {
      await stopServer();
      await held.stop();
      rmSync(work, { recursive: true, force: true });
    }
  };
}
