// SPDX-License-Identifier: Apache-2.0
// Real engines on the processor (spec F20, D-F20-52, D-F20-55; E2E-9): the nightly's job `engines`.
//
//   node nightly/real-engines.ts --fire <fire> --kb <the knowledge base's checkout> --kb-tool <kb> --work <folder>
//
// Over a test build of the knowledge base (its spec K16) and on this machine's processor, it does
// what a person does: a plan for the three slots the test catalogue serves on Linux, the setup —
// engines' archives and models downloaded and checked against their pins, engines started,
// proven and measured, `DONE` — the endpoint asked once in each slot's route, and an undo that
// takes it all back. Each recipe variant the run carried out is printed as one run log of the
// knowledge base's (`KB-RUN-LOG <json>`, its `R-K16-4`).
//
// Nothing here waits for a length of time: every wait is for a program's line or end, or an
// answer, within a bound (D-F20-48). Nothing of the machine is changed but the work folder.

import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { expired, ok, run, startUntilLine, type Started } from '../src/process.ts';
import { osOf, runLogs, type JournalRecord } from './run-logs.ts';

/** The slots the test catalogue serves on Linux (K16 §3), and what the plan is asked for. */
const SLOTS = ['text', 'embeddings', 'stt'] as const;
const PLAN = ['--intent', 'fastest', '--workload', 'chat', '--slots', SLOTS.join(','), '--brain', 'none', '--device', 'cpu'];
/** A test entry's id (K16, D-K16-5). */
const TEST_ENTRY = /^model\.test-/;

/** A command that reads, signs or asks. */
const COMMAND = 2 * 60_000;
/** The knowledge base's test build: validated and compiled whole. */
const COMPILE = 10 * 60_000;
/** A plan, with the full probe's measurements. */
const PLANNING = 5 * 60_000;
/** A whole setup: three engines and three models downloaded, started, proven and measured. */
const SETUP = 45 * 60_000;
/** One request to a real engine on a shared processor. */
const REQUEST = 5 * 60_000;

function argument(name: string): string {
  const index = process.argv.indexOf(`--${name}`);
  const value = index === -1 ? undefined : process.argv[index + 1];
  if (value === undefined) throw new Error(`--${name} is needed`);
  return resolve(value);
}

const fireProgram = argument('fire');
const kb = argument('kb');
const kbTool = argument('kb-tool');
const work = argument('work');
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
const root = join(work, 'root');
const release = join(work, 'kb-release');
const keys = join(work, 'keys');
const trusted = join(work, 'kb-keys');
const logs = join(work, 'run-logs');

const step = (what: string): void => {
  process.stdout.write(`\n== ${what} ==\n`);
};
/** A command run to its end and held to exit code 0, its output printed. */
async function say(what: string, program: string, args: readonly string[], bound = COMMAND, cwd = work): Promise<string> {
  process.stdout.write(`$ ${[program === fireProgram ? 'fire' : program === kbTool ? 'kb' : program, ...args].join(' ')}\n`);
  const ran = await ok(what, program, args, bound, { cwd });
  process.stdout.write(ran.stdout + ran.stderr);
  return ran.stdout;
}
const fire = (what: string, args: readonly string[], bound = COMMAND): Promise<string> => say(what, fireProgram, [...args, '--state-dir', root], bound);
/** The first JSON document a command printed. */
const document = <T>(printed: string): T => JSON.parse(printed.split(/\r?\n/).find((line) => line.startsWith('{')) ?? 'null') as T;

/** An answer of Fire's or of the endpoint, within its bound. */
async function answer(what: string, url: string, init: RequestInit, bound = REQUEST): Promise<{ status: number; text: string }> {
  const asked = fetch(url, init).then(async (response) => ({ status: response.status, text: await response.text() }));
  return Promise.race([asked, expired(what, bound, () => '')]);
}

step('the knowledge base’s test build, signed with a key made for tonight (K16, D-K16-6)');
await say('kb compile --test', kbTool, ['compile', '--test', '--channel', 'edge', '--root', kb, '--out', release], COMPILE, kb);
await say('kb keygen', kbTool, ['keygen', '--out-dir', keys, '--name', 'nightly']);
await say('kb sign', kbTool, ['sign', '--manifest', join(release, 'manifest.json'), '--role', 'dev', '--key-file', join(keys, 'nightly.key')]);
await say('kb verify --allow-test', kbTool, ['verify', '--manifest', join(release, 'manifest.json'), '--key', `dev=${join(keys, 'nightly.pub')}`, '--channel', 'edge', '--allow-test']);
// Fire reads a folder of keys named <role>-<name>.pub; the secret half goes no further.
mkdirSync(trusted, { recursive: true });
cpSync(join(keys, 'nightly.pub'), join(trusted, 'dev-nightly.pub'));
rmSync(join(keys, 'nightly.key'), { force: true });

step('a new root, and the test build synced into it');
await fire('fire state init', ['state', 'init']);
await fire('fire kb sync', ['kb', 'sync', '--kb-source', release, '--kb-keys', trusted, '--channel', 'edge', '--json']);

step('what the machine says of its processor, and the facts the serve recipes read from it');
// A recipe's parameter bound to a fact the probe does not report makes the recipe unavailable
// (PARAM_UNRESOLVED): printed here, so that a plan refused for it says which fact and what the
// probe holds, inside the runner's container.
{
  interface Probe {
    cpu?: { cores?: unknown; threads?: unknown; affinity?: unknown; quota?: unknown; model?: unknown; vendor?: unknown };
    unknown?: unknown[];
  }
  const probed = document<Probe>(await ok('fire probe --json', fireProgram, ['probe', '--json'], COMMAND, { cwd: work }).then((ran) => ran.stdout));
  process.stdout.write(`the probe's processor: ${JSON.stringify(probed.cpu ?? null)}\n`);
  const unreported = (probed.unknown ?? []).filter((fact) => JSON.stringify(fact).includes('cpu'));
  process.stdout.write(`the probe's unreported processor facts: ${JSON.stringify(unreported)}\n`);
  for (const engine of ['llama-cpp', 'whisper-cpp']) {
    const recipe = join(kb, 'engines', engine, 'recipes', 'serve.yaml');
    if (!existsSync(recipe)) continue;
    const bound = [...readFileSync(recipe, 'utf8').matchAll(/^ {2}([a-z_]+):\n(?:(?! {2}[a-z_]+:\n).*\n)*? {4}fact: (\S+)/gm)].map((found) => `${found[1] ?? ''} <- ${found[2] ?? ''}`);
    process.stdout.write(`engine.${engine}/serve reads: ${bound.join(', ')}\n`);
  }
}

step('the plan: three slots, each decided by a test entry, before anything is downloaded');
interface Review {
  outcome?: string;
  slots?: { slot?: string; chosen?: { candidate?: { model?: string } } | null }[];
  consents?: { flag: string }[];
}
const review = document<Review>(await fire('fire plan', ['plan', ...PLAN, '--json'], PLANNING));
const chosen = new Map((review.slots ?? []).map((one) => [one.slot ?? '', one.chosen?.candidate?.model]));
for (const slot of SLOTS) {
  const model = chosen.get(slot);
  if (model === undefined) throw new Error(`the plan decided no model for the slot ${slot}`);
  // Until Fire can name each slot's model (K16's R-K16-1) the ranking chooses; a catalogue model
  // would be hundreds of megabytes more, so the run stops here rather than download it.
  if (!TEST_ENTRY.test(model)) throw new Error(`the plan chose ${model} for ${slot}, which is not a test entry: stopping before any download`);
  process.stdout.write(`${slot}: ${model}\n`);
}
const consents = (review.consents ?? []).flatMap((need) => ['--consent', need.flag]);

/** The run logs of the knowledge base (R-K16-4), from a run's journal: printed and kept, whatever the run's outcome. */
async function handOn(records: readonly JournalRecord[]): Promise<void> {
  const version = (await ok('fire --version', fireProgram, ['--version'], COMMAND)).stdout.split(' ')[1] ?? '';
  const where = { os: osOf(existsSync('/etc/os-release') ? readFileSync('/etc/os-release', 'utf8') : ''), date: new Date().toISOString().slice(0, 10), fireVersion: version };
  mkdirSync(logs, { recursive: true });
  for (const log of runLogs(records, where)) {
    writeFileSync(join(logs, `${log.run_id}.json`), `${JSON.stringify(log, null, 2)}\n`);
    process.stdout.write(`KB-RUN-LOG ${JSON.stringify(log)}\n`);
  }
}

step('the setup, carried out to DONE');
try {
  await fire('fire setup', ['setup', ...PLAN, '--yes', '--headless', ...consents, '--json'], SETUP);
} catch (error) {
  // A setup that stopped names its run's folder: the end of its journal says where and why, and a
  // variant that failed is evidence for the knowledge base too.
  const folder = /\((runs\/run_[0-9A-Z]{26})\)/.exec(error instanceof Error ? error.message : '')?.[1];
  const file = folder === undefined ? undefined : join(root, folder, 'journal.jsonl');
  if (file !== undefined && existsSync(file)) {
    const records = readFileSync(file, 'utf8')
      .split(/\r?\n/)
      .filter((line) => line.trim() !== '')
      .map((line) => JSON.parse(line) as JournalRecord);
    step(`where the setup stopped: the last records of ${folder ?? ''}/journal.jsonl`);
    for (const record of records.slice(-8)) process.stdout.write(`${JSON.stringify(record).slice(0, 1500)}\n`);
    // Every record of the action that failed, whole: what it recorded and what it found.
    const failed = /action (\d+) of \d+ failed/.exec(error instanceof Error ? error.message : '')?.[1];
    if (failed !== undefined) {
      step(`every record of action ${failed}, whole`);
      for (const record of records) {
        if (String(record.outputs?.['action']) === failed) process.stdout.write(`${JSON.stringify(record)}\n`);
      }
    }
    await handOn(records).catch((wrong: unknown) => process.stdout.write(`no run log: ${String(wrong)}\n`));
  }
  // What is on disk: the engines' folders as unpacked, and each archive fetched, as tar lists it.
  step('the engines’ folders, and the archives fetched');
  const show = async (what: string, program: string, args: readonly string[]): Promise<void> => {
    const ran = await run(what, program, args, COMMAND, { cwd: work }).catch((wrong: unknown) => ({ code: null, stdout: '', stderr: String(wrong) }));
    process.stdout.write(`$ ${program} ${args.join(' ')}\n${ran.stdout.split('\n').slice(0, 80).join('\n')}${ran.stderr}\n`);
  };
  if (existsSync(join(root, 'engines'))) await show('ls', 'ls', ['-laR', join(root, 'engines')]);
  const blobs = join(root, 'store', 'blobs');
  for (const blob of existsSync(blobs) ? readdirSync(blobs) : []) {
    const head = readFileSync(join(blobs, blob)).subarray(0, 2);
    // A gzip stream begins 1f 8b: an engine's archive, and not a model's file.
    if (head[0] === 0x1f && head[1] === 0x8b) await show('tar', 'tar', ['-tvzf', join(blobs, blob)]);
  }
  throw error;
}

step('the endpoint: each slot asked once in its own route');
let server: Started | undefined;
try {
  const begun = await startUntilLine('fire serve to say it listens', fireProgram, ['serve', '--port', '0', '--json', '--state-dir', root], (line) => line.startsWith('{') && line.includes('"listening"'), COMMAND, { cwd: work });
  server = begun.started;
  const serving = JSON.parse(begun.line) as { base_url: string };
  const admin = { authorization: `Bearer ${readFileSync(join(root, 'admin.token'), 'utf8').trim()}` };
  interface Status {
    setup?: { run_id?: string | null } | null;
    endpoint?: { base_url?: string; models?: { model: string; slot: string; serving?: boolean }[] } | null;
  }
  const status = JSON.parse((await answer('the status', `${serving.base_url}/status`, { headers: admin })).text) as Status;
  const run = status.setup?.run_id;
  const endpoint = status.endpoint?.base_url;
  const models = status.endpoint?.models ?? [];
  if (typeof run !== 'string' || endpoint === undefined) throw new Error(`the status names no run or no endpoint: ${JSON.stringify(status).slice(0, 400)}`);
  for (const slot of SLOTS) if (!models.some((one) => one.slot === slot)) throw new Error(`the endpoint serves no model for the slot ${slot}`);

  // A key, as a program of this machine would be given one. Its text is used here and printed nowhere.
  const made = document<{ key: string }>((await ok('fire keys create', fireProgram, ['keys', 'create', 'nightly', '--json', '--state-dir', root], COMMAND, { cwd: work })).stdout);
  const keyed = { authorization: `Bearer ${made.key}` };
  const json = { ...keyed, 'content-type': 'application/json' };
  for (const { model, slot } of models) {
    let got: { status: number; text: string };
    if (slot === 'text') {
      got = await answer(`a completion of ${model}`, `${endpoint}/chat/completions`, { method: 'POST', headers: json, body: JSON.stringify({ model, messages: [{ role: 'user', content: 'Say hello.' }], max_tokens: 16 }) });
      const body = JSON.parse(got.text) as { choices?: { message?: { content?: string }; finish_reason?: string }[] };
      const first = body.choices?.[0];
      if (got.status !== 200 || first === undefined || (typeof first.message?.content !== 'string' && typeof first.finish_reason !== 'string')) throw new Error(`text: ${String(got.status)} ${got.text.slice(0, 400)}`);
    } else if (slot === 'embeddings') {
      got = await answer(`an embedding of ${model}`, `${endpoint}/embeddings`, { method: 'POST', headers: json, body: JSON.stringify({ model, input: 'Say hello.' }) });
      const body = JSON.parse(got.text) as { data?: { embedding?: unknown[] }[] };
      const vector = body.data?.[0]?.embedding;
      if (got.status !== 200 || !Array.isArray(vector) || vector.length === 0 || !vector.every((value) => typeof value === 'number')) throw new Error(`embeddings: ${String(got.status)} ${got.text.slice(0, 400)}`);
    } else if (slot === 'stt') {
      const form = new FormData();
      form.append('model', model);
      form.append('file', new Blob([readFileSync(join(kb, 'bench', 'clips', 'speech-en-3s.wav'))], { type: 'audio/wav' }), 'speech-en-3s.wav');
      got = await answer(`a transcription of ${model}`, `${endpoint}/audio/transcriptions`, { method: 'POST', headers: keyed, body: form });
      const body = JSON.parse(got.text) as { text?: string };
      if (got.status !== 200 || typeof body.text !== 'string' || body.text.trim() === '') throw new Error(`stt: ${String(got.status)} ${got.text.slice(0, 400)}`);
    } else {
      continue;
    }
    process.stdout.write(`${slot} (${model}): ${String(got.status)} ${got.text.slice(0, 200)}\n`);
  }

  step('the run’s logs, one for each recipe variant it carried out (K16, R-K16-4)');
  const journal = JSON.parse((await answer('the run’s journal', `${serving.base_url}/runs/${run}/journal`, { headers: admin })).text) as { records: JournalRecord[] };
  await handOn(journal.records);
} finally {
  if (server !== undefined) {
    // As a person stops it: the server ends in order, its engines first.
    const stopped = await ok('fire stop', fireProgram, ['stop', '--state-dir', root], COMMAND, { cwd: work }).catch(() => undefined);
    if (stopped === undefined) await server.end();
    else await server.ended(COMMAND).catch(() => server?.end());
  }
}

step('the undo: every run taken back, the models with it');
await fire('fire undo', ['undo', '--all', '--models', '--json'], SETUP);
const left = (folder: string): string[] => (existsSync(folder) ? readdirSync(folder, { recursive: true }).map(String) : []);
const stored = left(join(root, 'store', 'blobs'));
const engines = left(join(root, 'engines'));
if (stored.length > 0 || engines.length > 0) throw new Error(`the undo left ${String(stored.length)} stored file(s) and ${String(engines.length)} engine file(s)`);
process.stdout.write('\nreal engines on the processor: OK\n');
