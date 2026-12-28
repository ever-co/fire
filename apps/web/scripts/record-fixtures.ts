// SPDX-License-Identifier: Apache-2.0
// Records a set of fixtures from the running pair (spec F13, D-F13-20, D-F13-52).
//
//   node scripts/record-fixtures.ts --set <name> --through <port> [--fire <port>]
//        [--what resources,refusals,stopped,stream] [--stream-seconds <n>]
//        [--judged <slot>] [--intents <intent,intent>]
//   node scripts/record-fixtures.ts --flow <name> --through <port> [--out <folder>]
//
// `--out` names the folder the set is written under, as `<folder>/<set>/`, in place of this
// application's `fixtures/`: the recording-drift gate records there, and never over a committed
// set (spec F20, D-F20-49). Wherever a set is written, what an earlier recording left there is
// removed first — its note alone is kept, to be brought up to date by whoever recorded.
//
// `--flow` records one of the five flows of a whole setup (`flows.ts`) into the set of its name:
// every read and every command in order — a command's body beside its answer, and the headers
// that matter, never `Authorization` (the forwarder holds the session) — with the stream recorded
// throughout and marked by how many commands had been sent when each piece arrived. The text of a
// key made while recording is replaced by zeros of its shape, and `recording.json` names the
// replacement.
//
// `--judged` also records the catalogue judged for this machine, for that slot and for each
// intent of the contract (or only those `--intents` names), and for one model: the one the newest
// review chose. `--what stream` records the stream alone, for as long as `--stream-seconds` says,
// so that a `fire plan` run meanwhile in another terminal is recorded as it happens.
//
// `--through` is the port of this application's development server, whose forwarder stands in
// front of Fire: what is recorded is what a page receives. `--fire` is Fire's own port, and is
// used only for the refusals Fire gives a caller that reaches it directly and without a token.
//
// Each body is written exactly as it was served, but for that key and for the path of the saved
// machine profile, which says where on somebody's machine the recording was made: a neutral path
// takes its place. The recorder holds no token, asks for none,
// never calls the two routes that return one, and stops if a body looks as if it held one.

import { randomBytes } from 'node:crypto';
import { mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { request, type ClientRequest } from 'node:http';
import { resolve, sep } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

import { FLOWS, type Recorder, type Status } from './flows.ts';

import { vocabulary } from '../src/shared/api/vocabulary.gen.ts';

const ADDRESS = '127.0.0.1';
const TOKEN_SHAPED = /fire_(adm|lch|ses)_/;
/** The path of the saved machine profile in a body, as JSON text, on any operating system. */
const PROFILE_PATH = /"path":"(?:[^"\\]|\\.)*(?:\\\\|\/)machine(?:\\\\|\/)profile\.json"/g;
/** What a recording holds in its place. */
const NEUTRAL_PROFILE_PATH = `"path":${JSON.stringify('C:\\fire\\state\\machine\\profile.json')}`;

/** A body as it is written: byte for byte as it was served when it holds no such path. */
function withoutPlace(body: Buffer): Buffer {
  const text = body.toString('utf8');
  const neutral = text.replace(PROFILE_PATH, () => NEUTRAL_PROFILE_PATH);
  return neutral === text ? body : Buffer.from(neutral);
}
/** A run id of the right shape that no state root holds. */
const NO_SUCH_RUN = 'run_00000000000000000000000000';
/** A model id of the right shape that no release holds. */
const NO_SUCH_MODEL = 'model.not-in-any-release';

interface Exchange {
  name: string;
  file: string;
  /** The file a command's body was written to. */
  body_file?: string;
  to: 'forwarder' | 'fire';
  method: string;
  path: string;
  sent: Record<string, string>;
  status: number;
  content_type: string | null;
}

interface Answer {
  status: number;
  contentType: string | null;
  body: Buffer;
}

function argument(name: string): string | undefined {
  const index = process.argv.indexOf(`--${name}`);
  return index === -1 ? undefined : process.argv[index + 1];
}

function port(name: string, required: boolean): number | undefined {
  const value = argument(name);
  if (value === undefined) {
    if (required) throw new Error(`--${name} <port> is needed`);
    return undefined;
  }
  const parsed = Number(value);
  if (!Number.isInteger(parsed) || parsed < 1 || parsed > 65_535) throw new Error(`--${name} is not a port`);
  return parsed;
}

/** One request, with exactly the headers given. `forMs` ends a stream after that long. */
function ask(to: number, method: string, path: string, headers: Record<string, string>, forMs?: number, body?: Buffer): Promise<Answer> {
  return new Promise((resolve, reject) => {
    const outgoing = request({ host: ADDRESS, port: to, method, path, agent: false, setHost: false, headers });
    outgoing.on('error', reject);
    outgoing.on('response', (incoming) => {
      const chunks: Buffer[] = [];
      const done = (): void =>
        resolve({
          status: incoming.statusCode ?? 0,
          contentType: incoming.headers['content-type'] ?? null,
          body: Buffer.concat(chunks)
        });
      incoming.on('data', (chunk: Buffer) => chunks.push(chunk));
      incoming.on('end', done);
      incoming.on('error', done);
      if (forMs !== undefined) {
        setTimeout(() => {
          done();
          outgoing.destroy();
        }, forMs);
      }
    });
    outgoing.end(body);
  });
}

const flowName = argument('flow');
const set = argument('set') ?? flowName;
if (set === undefined || !/^[a-z0-9-]+$/.test(set)) throw new Error('--set <name> is needed, in lower case with dashes');
if (flowName !== undefined && FLOWS[flowName] === undefined) throw new Error(`--flow is one of ${Object.keys(FLOWS).join(', ')}`);
const through = port('through', true) as number;
const fire = port('fire', false);
const what = new Set((argument('what') ?? 'resources').split(','));
const streamSeconds = Number(argument('stream-seconds') ?? '17');
const judgedSlot = argument('judged');
const judgedIntents = argument('intents')?.split(',') ?? vocabulary.Intent.map((entry) => entry.word);
const judged = (intent: string, more = ''): string => `/fire/v1/catalog/models?slot=${judgedSlot ?? ''}&intent=${intent}${more}`;

const out = argument('out');
const folder = out === undefined ? fileURLToPath(new URL(`../fixtures/${set}/`, import.meta.url)) : `${resolve(out, set)}${sep}`;
// A set is recorded whole: what an earlier recording left is removed first, the note aside.
mkdirSync(folder, { recursive: true });
for (const name of readdirSync(folder)) if (name !== 'NOTE.md') rmSync(`${folder}${name}`, { recursive: true, force: true });
const exchanges: Exchange[] = [];

async function record(
  name: string,
  to: 'forwarder' | 'fire',
  method: string,
  path: string,
  extra: Record<string, string> = {},
  forMs?: number
): Promise<Answer> {
  const target = to === 'forwarder' ? through : fire;
  if (target === undefined) throw new Error('--fire <port> is needed for this set');
  const sent = { host: `${ADDRESS}:${target}`, accept: forMs === undefined ? 'application/json' : 'text/event-stream', ...extra };
  const answer = await ask(target, method, path, sent, forMs);
  if (TOKEN_SHAPED.test(answer.body.toString('latin1'))) {
    throw new Error(`${name}: the body looks as if it held a token; nothing was written`);
  }
  // A body is kept as JSON only when the answer says it is; anything else is kept as text.
  const file = `${name}.${answer.contentType?.startsWith('application/json') === true ? 'json' : 'txt'}`;
  writeFileSync(`${folder}${file}`, withoutPlace(answer.body));
  exchanges.push({ name, file, to, method, path, sent, status: answer.status, content_type: answer.contentType });
  process.stdout.write(`${String(answer.status)} ${method} ${path} -> ${file}\n`);
  return answer;
}

function parsed(answer: Answer): Record<string, unknown> | null {
  if (answer.status !== 200) return null;
  return JSON.parse(answer.body.toString('utf8')) as Record<string, unknown>;
}

/** A data-plane key's text (F11 D-F11-8), and what a recording holds in its place. */
const KEY = /^(fire_key_)([0-9a-f]{64})$/;
const replaced: { exchange: string; field: string; with: string }[] = [];
/** The stream of a flow: its bytes, and for each piece how many commands had been sent when it arrived. */
const streamChunks: Buffer[] = [];
const marks: { offset: number; after: number }[] = [];
let commandsSent = 0;
let streamRequest: ClientRequest | undefined;

/** Records a command: its body beside its answer, the headers that matter, and the one replacement. */
async function command(name: string, path: string, body: unknown, keyed: boolean): Promise<{ status: number; document: unknown }> {
  const text = body === undefined ? undefined : Buffer.from(JSON.stringify(body));
  const sent: Record<string, string> = {
    host: `${ADDRESS}:${through}`,
    accept: 'application/json',
    // The development server's own page, as the forwarder asks of a command (D-F13-31).
    origin: `http://${ADDRESS}:${through}`,
    'content-length': String(text?.length ?? 0),
    ...(text === undefined ? {} : { 'content-type': 'application/json' }),
    ...(keyed ? { 'idempotency-key': randomBytes(24).toString('base64url') } : {})
  };
  const answer = await ask(through, 'POST', path, sent, undefined, text);
  commandsSent += 1;
  let served = answer.body;
  let document: unknown;
  try {
    document = JSON.parse(served.toString('utf8'));
  } catch {
    document = undefined;
  }
  // The one field replaced: the text of a key made here, by zeros of its shape (D-F13-52).
  const made = document !== null && typeof document === 'object' ? (document as { key?: unknown }).key : undefined;
  if (answer.status === 201 && typeof made === 'string' && KEY.test(made)) {
    const zeros = made.replace(KEY, (_all, prefix: string, digits: string) => `${prefix}${'0'.repeat(digits.length)}`);
    served = Buffer.from(served.toString('utf8').replace(made, zeros));
    document = { ...(document as object), key: zeros };
    replaced.push({ exchange: name, field: 'key', with: 'zeros of the same shape' });
  }
  if (TOKEN_SHAPED.test(served.toString('latin1'))) throw new Error(`${name}: the body looks as if it held a token; nothing was written`);
  const file = `${name}.${answer.contentType?.startsWith('application/json') === true ? 'json' : 'txt'}`;
  writeFileSync(`${folder}${file}`, served);
  const bodyFile = text === undefined ? undefined : `${name}.body.json`;
  if (bodyFile !== undefined && text !== undefined) writeFileSync(`${folder}${bodyFile}`, text);
  exchanges.push({ name, file, ...(bodyFile === undefined ? {} : { body_file: bodyFile }), to: 'forwarder', method: 'POST', path, sent, status: answer.status, content_type: answer.contentType });
  process.stdout.write(`${String(answer.status)} POST ${path} -> ${file}\n`);
  return { status: answer.status, document };
}

/**
 * The same command twice at once (it has no body and no key): recorded as the one Fire accepted, then the one it
 * refused because the first was still at work. Which of the two requests Fire took first is not kept: they are the same.
 */
async function together(accepted: string, refused: string, path: string): Promise<void> {
  const sent: Record<string, string> = {
    host: `${ADDRESS}:${through}`,
    accept: 'application/json',
    origin: `http://${ADDRESS}:${through}`,
    'content-length': '0'
  };
  const answers = await Promise.all([ask(through, 'POST', path, sent), ask(through, 'POST', path, sent)]);
  commandsSent += 2;
  const taken = answers.find((answer) => answer.status === 202);
  const turnedAway = answers.find((answer) => answer !== taken);
  if (taken === undefined || turnedAway === undefined || turnedAway.status === 202) {
    throw new Error(`${accepted}, ${refused}: the two were answered ${answers.map((answer) => String(answer.status)).join(' and ')}; one was to be accepted and the other refused while it ran`);
  }
  for (const [name, answer] of [
    [accepted, taken],
    [refused, turnedAway]
  ] as const) {
    if (TOKEN_SHAPED.test(answer.body.toString('latin1'))) throw new Error(`${name}: the body looks as if it held a token; nothing was written`);
    const file = `${name}.${answer.contentType?.startsWith('application/json') === true ? 'json' : 'txt'}`;
    writeFileSync(`${folder}${file}`, answer.body);
    exchanges.push({ name, file, to: 'forwarder', method: 'POST', path, sent, status: answer.status, content_type: answer.contentType });
    process.stdout.write(`${String(answer.status)} POST ${path} -> ${file}\n`);
  }
}

/** A document read only to know when to go on: never recorded. */
async function peek(path: string): Promise<unknown> {
  const answer = await ask(through, 'GET', path, { host: `${ADDRESS}:${through}`, accept: 'application/json' });
  return JSON.parse(answer.body.toString('utf8')) as unknown;
}

async function until(what: string, read: () => Promise<boolean>): Promise<void> {
  const deadline = Date.now() + 15 * 60_000;
  process.stdout.write(`waiting for ${what}\n`);
  while (!(await read())) {
    if (Date.now() > deadline) throw new Error(`gave up waiting for ${what}`);
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

if (flowName !== undefined) {
  // The stream, throughout: each piece marked by how many commands had been sent when it arrived.
  let length = 0;
  streamRequest = request({ host: ADDRESS, port: through, method: 'GET', path: '/fire/v1/events', agent: false, setHost: false, headers: { host: `${ADDRESS}:${through}`, accept: 'text/event-stream' } });
  streamRequest.on('response', (incoming) => {
    incoming.on('data', (chunk: Buffer) => {
      streamChunks.push(chunk);
      length += chunk.length;
      marks.push({ offset: length, after: commandsSent });
    });
  });
  streamRequest.on('error', () => undefined);
  streamRequest.end();

  const recorder: Recorder = {
    async get(name, path) {
      const answer = await record(name, 'forwarder', 'GET', path);
      try {
        return JSON.parse(answer.body.toString('utf8')) as unknown;
      } catch {
        return undefined;
      }
    },
    post: (name, path, body, options) => command(name, path, body, options?.keyed === true),
    together,
    async waitFor(what, holds) {
      let last: Status = { state: '' };
      await until(what, async () => {
        last = (await peek('/fire/v1/status')) as Status;
        return holds(last);
      });
      return last;
    },
    async waitForRun(what, runId, holds) {
      await until(what, async () => holds((await peek(`/fire/v1/runs/${runId}`)) as { state: string }));
    },
    async waitUntil(what, path, holds) {
      let last: unknown;
      await until(what, async () => {
        last = await peek(typeof path === 'function' ? path() : path);
        return holds(last);
      });
      return last;
    },
    async pause(what) {
      const lines = createInterface({ input: process.stdin, output: process.stdout });
      await new Promise<void>((resolve) => lines.question(`${what}\n`, () => resolve()));
      lines.close();
    }
  };
  await (FLOWS[flowName] as (recorder: Recorder) => Promise<void>)(recorder);
  // What Fire says of the flow's last command goes to the stream beside that command's answer, not before it.
  // One more answer is waited for — a read that is not recorded — so that the event is in the recording too.
  await peek('/fire/v1/status');
  streamRequest.destroy();
  const stream = Buffer.concat(streamChunks);
  if (TOKEN_SHAPED.test(stream.toString('latin1'))) throw new Error('the stream looks as if it held a token; nothing was written');
  writeFileSync(`${folder}events.txt`, stream);
  writeFileSync(
    `${folder}recording.json`,
    `${JSON.stringify(
      {
        set,
        flow: flowName,
        recorded_at: new Date().toISOString(),
        fire: null,
        kb: null,
        exchanges,
        stream: { file: 'events.txt', marks },
        replaced
      },
      null,
      2
    )}\n`
  );
  process.stdout.write(`recorded ${String(exchanges.length)} exchanges and the stream into ${folder}; bring its NOTE.md up to date\n`);
  process.exit(0);
}

let chosenModel: string | undefined;
const status = parsed(await record('status', 'forwarder', 'GET', '/fire/v1/status'));
const kb = parsed(await record('kb', 'forwarder', 'GET', '/fire/v1/kb'));

if (what.has('stream')) {
  await record('events', 'forwarder', 'GET', '/fire/v1/events', {}, streamSeconds * 1000);
}

/** Whether the server says it serves a resource (`status.api_features`): the page asks for it then. */
const serves = (feature: string): boolean =>
  Array.isArray(status?.['api_features']) && (status['api_features'] as unknown[]).includes(feature);

if (what.has('resources')) {
  await record('machine', 'forwarder', 'GET', '/fire/v1/machine');
  await record('machine-class', 'forwarder', 'GET', '/fire/v1/machine/class');
  await record('brain', 'forwarder', 'GET', '/fire/v1/brain');
  await record('catalog', 'forwarder', 'GET', '/fire/v1/catalog');
  // What a server of M3 on serves beside the plan, and the page reads where it is served.
  if (serves('services')) await record('services', 'forwarder', 'GET', '/fire/v1/services');
  if (serves('active')) await record('active', 'forwarder', 'GET', '/fire/v1/active');
  const runs = parsed(await record('runs', 'forwarder', 'GET', '/fire/v1/runs'));
  const list = Array.isArray(runs?.['runs']) ? (runs['runs'] as { run_id: string }[]) : [];
  for (const [index, run] of list.entries()) {
    const name = `run-${String(index + 1)}`;
    await record(name, 'forwarder', 'GET', `/fire/v1/runs/${run.run_id}`);
    await record(`${name}.plan`, 'forwarder', 'GET', `/fire/v1/runs/${run.run_id}/plan`);
    const review = parsed(await record(`${name}.review`, 'forwarder', 'GET', `/fire/v1/runs/${run.run_id}/review`));
    // The model the newest review chose is the one the judged catalogue is asked about below.
    const slots = Array.isArray(review?.['slots']) ? (review['slots'] as { chosen?: { candidate?: { model?: string } } | null }[]) : [];
    for (const slot of slots) chosenModel = slot.chosen?.candidate?.model ?? chosenModel;
    await record(`${name}.journal`, 'forwarder', 'GET', `/fire/v1/runs/${run.run_id}/journal`);
    if (serves('run_bench')) await record(`${name}.bench`, 'forwarder', 'GET', `/fire/v1/runs/${run.run_id}/bench`);
    if (serves('run_tuning')) await record(`${name}.tuning`, 'forwarder', 'GET', `/fire/v1/runs/${run.run_id}/tuning`);
  }
  if (judgedSlot !== undefined) {
    for (const intent of judgedIntents) await record(`judged-${intent}`, 'forwarder', 'GET', judged(intent));
    if (chosenModel !== undefined) {
      await record('judged-one-model', 'forwarder', 'GET', judged(judgedIntents[0] ?? '', `&model=${chosenModel}`));
    }
  }
  await record('events', 'forwarder', 'GET', '/fire/v1/events', {}, streamSeconds * 1000);
}

if (what.has('stopped')) {
  // With Fire stopped, the stream's address answers like any other: with the forwarder's document.
  await record('events', 'forwarder', 'GET', '/fire/v1/events', { accept: 'text/event-stream' });
}

if (what.has('refusals')) {
  // A foreign host name is refused by the development server's own host check, in its own
  // words, before the forwarder sees it. The forwarder's check is behind it and answers for a
  // name the development server lets through: the loopback address with another port.
  await record('development-server-foreign-host', 'forwarder', 'GET', '/fire/v1/status', { host: 'attacker.example' });
  await record('forwarder-other-port', 'forwarder', 'GET', '/fire/v1/status', { host: `${ADDRESS}:1` });
  // What the forwarder refuses itself: nothing of these reaches Fire.
  await record('forwarder-foreign-origin', 'forwarder', 'GET', '/fire/v1/status', { origin: 'http://attacker.example' });
  await record('forwarder-cross-site', 'forwarder', 'GET', '/fire/v1/status', { 'sec-fetch-site': 'cross-site' });
  await record('forwarder-post', 'forwarder', 'POST', '/fire/v1/status');
  // What Fire refuses, through the forwarder, session and all.
  await record('credential-in-address', 'forwarder', 'GET', '/fire/v1/status?token=not-a-token');
  await record('query-not-allowed', 'forwarder', 'GET', '/fire/v1/status?verbose=1');
  await record('unknown-path', 'forwarder', 'GET', '/fire/v1/nothing-here');
  await record('unknown-run', 'forwarder', 'GET', `/fire/v1/runs/${NO_SUCH_RUN}`);
  await record('unknown-run.plan', 'forwarder', 'GET', `/fire/v1/runs/${NO_SUCH_RUN}/plan`);
  if (judgedSlot !== undefined) {
    const first = judgedIntents[0] ?? '';
    await record('judged-unknown-model', 'forwarder', 'GET', judged(first, `&model=${NO_SUCH_MODEL}`));
    await record('judged-unknown-intent', 'forwarder', 'GET', judged('cleverest'));
    await record('judged-no-intent', 'forwarder', 'GET', `/fire/v1/catalog/models?slot=${judgedSlot}`);
  }
  // What Fire answers a caller that reaches it directly, without a token. The last is exactly
  // what a page served on the development server's port would send.
  await record('fire-no-token', 'fire', 'GET', '/fire/v1/status');
  await record('fire-foreign-host', 'fire', 'GET', '/fire/v1/status', { host: 'attacker.example' });
  await record('fire-page-on-another-port', 'fire', 'GET', '/fire/v1/status', { origin: `http://${ADDRESS}:${String(through)}` });
}

const pick = (from: Record<string, unknown> | null, names: string[]): Record<string, unknown> | null =>
  from === null ? null : Object.fromEntries(names.map((name) => [name, from[name] ?? null]));

writeFileSync(
  `${folder}recording.json`,
  `${JSON.stringify(
    {
      set,
      recorded_at: new Date().toISOString(),
      fire: pick(status, ['version', 'commit', 'channel', 'profile', 'target']),
      kb: pick(kb, ['release', 'channel', 'source_repo', 'source_commit', 'trust']),
      exchanges
    },
    null,
    2
  )}\n`
);
process.stdout.write(`recorded ${String(exchanges.length)} exchanges into ${folder}\n`);
