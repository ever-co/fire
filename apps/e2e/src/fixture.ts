// SPDX-License-Identifier: Apache-2.0
// The recorder's fixture of F12's path test, started and held (spec F20, D-F20-46, D-F20-49).
//
// `the_recorders_fixture` (`crates/fire-cli/tests/path.rs`) writes into one folder a new state
// root, the development release and its key, the artifacts, the recorded machine and another one,
// and the folder that stands in for the operating system. It says `FIXTURE {…}` once every file is
// written, and then holds the listener the stand-in engines report to until a file named `stop`
// appears in the folder. The browser suite starts one for each worker, and the recording-drift
// gate one for each state root its sets are recorded on.

import { writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { startUntilLine } from './process.ts';

const PACKAGE = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const REPOSITORY = resolve(PACKAGE, '../..');

/** The build of the fixture may compile the workspace first; the pipeline has built it before. */
const BUILD_BOUND = 45 * 60_000;
/** The fixture's own end, once it is told to stop. */
const STOP_BOUND = 2 * 60_000;

/** What the fixture prints as `FIXTURE {…}`. */
export interface Fixture {
  folder: string;
  state: string;
  /** `serve` and the arguments that use the fixture's files. */
  serve: string[];
  /** The `fire` the test was built with. */
  binary: string;
  /** A download rate, in bytes a second, that holds the engine's archive about half a minute. */
  rate: number;
  /** The consent the release's plans ask for. */
  consent: string;
}

export interface Variant {
  /** The release's install recipes gain a variant that needs an administrator and a restart. */
  elevated?: boolean;
  /** The stand-in engine generates as many tokens as it is asked for, two milliseconds apart. */
  generates?: boolean;
}

export interface HeldFixture {
  fixture: Fixture;
  /** Tells the fixture it is done with, and waits until it has ended. */
  stop(): Promise<void>;
}

/** Starts the fixture in `folder`, which must be new, and waits for its `FIXTURE` line. */
export async function startFixture(folder: string, variant: Variant): Promise<HeldFixture> {
  const begun = await startUntilLine(
    'the recorder’s fixture (cargo test -p fire-cli --test path the_recorders_fixture)',
    'cargo',
    ['test', '--locked', '-p', 'fire-cli', '--test', 'path', '--', '--ignored', '--exact', 'the_recorders_fixture', '--nocapture'],
    (line) => line.startsWith('FIXTURE '),
    BUILD_BOUND,
    {
      cwd: REPOSITORY,
      env: {
        ...process.env,
        FIRE_RECORD_FIXTURE: folder,
        FIRE_RECORD_ELEVATED: variant.elevated === true ? '1' : '0',
        FIRE_RECORD_GENERATES: variant.generates === true ? '1' : '0'
      }
    }
  );
  return {
    fixture: JSON.parse(begun.line.slice('FIXTURE '.length)) as Fixture,
    async stop() {
      writeFileSync(join(folder, 'stop'), '');
      await begun.started.ended(STOP_BOUND).catch(() => begun.started.end());
    }
  };
}
