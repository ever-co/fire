// SPDX-License-Identifier: Apache-2.0
// The programs the suite starts, and how it waits for them (spec F20, D-F20-46, D-F20-48).
//
// A program is waited for by what it says or by its end — a line of its output, its exit — and
// never for a length of time. Every limit here is the bound of such a wait: when it passes, the
// wait fails and says what it was waiting for, with what the program had printed.

import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';

/** A program that was started and is still wanted. */
export interface Started {
  child: ChildProcess;
  /** Everything it has printed so far, on both of its outputs. */
  printed(): string;
  /** Ends it, by the handle this process holds, and waits until it has ended. */
  end(): Promise<void>;
  /** Waits until it has ended by itself, within `boundMs`. */
  ended(boundMs: number): Promise<void>;
}

export interface How {
  cwd?: string;
  env?: NodeJS.ProcessEnv;
}

/** How a program run to its end ended. */
export interface Ran {
  code: number | null;
  stdout: string;
  stderr: string;
}

/**
 * Starts a program and waits for the first line of its standard output that `holds` is true of.
 * Fails when the program ends first, or when `boundMs` passes: with what it printed, either way.
 */
export async function startUntilLine(
  what: string,
  command: string,
  args: readonly string[],
  holds: (line: string) => boolean,
  boundMs: number,
  how: How = {}
): Promise<{ started: Started; line: string }> {
  const child = spawn(command, [...args], { cwd: how.cwd, env: how.env, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
  let all = '';
  let rest = '';
  const exited = once(child, 'exit');
  const started: Started = {
    child,
    printed: () => all,
    async end() {
      if (child.exitCode === null && child.signalCode === null) child.kill();
      await exited;
    },
    async ended(bound) {
      await Promise.race([exited, expired(`${what} to end`, bound, () => all)]);
    }
  };
  const found = new Promise<string>((resolve, reject) => {
    child.on('error', (error) => reject(new Error(`${what} could not be started: ${error.message}`)));
    child.stderr.on('data', (chunk: Buffer) => (all += chunk.toString('utf8')));
    child.stdout.on('data', (chunk: Buffer) => {
      const text = chunk.toString('utf8');
      all += text;
      const lines = (rest + text).split(/\r?\n/);
      rest = lines.pop() ?? '';
      const line = lines.find(holds);
      if (line !== undefined) resolve(line);
    });
    child.on('exit', (code) => reject(new Error(`${what} ended (${String(code)}) before it said what was waited for:\n${all}`)));
  });
  try {
    const line = await Promise.race([found, expired(what, boundMs, () => all)]);
    return { started, line };
  } catch (error) {
    await started.end();
    throw error;
  }
}

/** Runs a program to its end, within `boundMs`, and gives what it printed and its exit code. */
export async function run(what: string, command: string, args: readonly string[], boundMs: number, how: How = {}): Promise<Ran> {
  const child = spawn(command, [...args], { cwd: how.cwd, env: how.env, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
  let stdout = '';
  let stderr = '';
  child.stdout.on('data', (chunk: Buffer) => (stdout += chunk.toString('utf8')));
  child.stderr.on('data', (chunk: Buffer) => (stderr += chunk.toString('utf8')));
  const closed = new Promise<number | null>((resolve, reject) => {
    child.on('error', (error) => reject(new Error(`${what} could not be started: ${error.message}`)));
    child.on('close', (code) => resolve(code));
  });
  try {
    const code = await Promise.race([closed, expired(what, boundMs, () => `${stdout}${stderr}`)]);
    return { code, stdout, stderr };
  } catch (error) {
    if (child.exitCode === null) child.kill();
    throw error;
  }
}

/** Runs a program to its end and holds it to exit code 0. */
export async function ok(what: string, command: string, args: readonly string[], boundMs: number, how: How = {}): Promise<Ran> {
  const ran = await run(what, command, args, boundMs, how);
  if (ran.code !== 0) throw new Error(`${what} ended with ${String(ran.code)}:\n${ran.stdout}${ran.stderr}`);
  return ran;
}

/** The bound of a wait: a promise that fails when it passes, saying what was waited for. */
export function expired(what: string, boundMs: number, printed: () => string): Promise<never> {
  const signal = AbortSignal.timeout(boundMs);
  return new Promise<never>((_, reject) => {
    signal.addEventListener('abort', () => reject(new Error(`gave up waiting for ${what} after ${String(Math.round(boundMs / 1000))} s; it had printed:\n${printed()}`)), {
      once: true
    });
  });
}
