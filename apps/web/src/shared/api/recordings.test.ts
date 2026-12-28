// SPDX-License-Identifier: Apache-2.0
// The recordings are what the contract says (spec F13, A-F13-4).
//
// Every recorded document is checked against the schema the server's OpenAPI document gives for
// its route, and every recorded refusal against the error document's schema. When the contract
// moves and a recording no longer fits, this is where it shows: record the set again.

import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { Ajv2020 } from 'ajv/dist/2020.js';
import { describe, expect, it } from 'vitest';

import { exchange, folder, recording, sets, text, type Exchange } from '../../test/recordings';
import type { FlowRecording } from '../../test/replay';
import { routes, writes } from './fire-v1.gen';
import { isForwarderDocument } from './forwarder-document';

const openapi = JSON.parse(
  readFileSync(fileURLToPath(new URL('../../../../../crates/fire-server/openapi/fire-v1.json', import.meta.url)), 'utf8')
) as object;

// The formats of the document are annotations for its own generator; only structure is checked.
const ajv = new Ajv2020({ strict: false, validateFormats: false, allErrors: true });
ajv.addSchema(openapi, 'fire');

function validator(schema: string): (value: unknown) => string[] {
  const validate = ajv.getSchema(`fire#/components/schemas/${schema}`);
  if (validate === undefined) throw new Error(`the contract has no schema named ${schema}`);
  return (value) => (validate(value) ? [] : (validate.errors ?? []).map((error) => `${error.instancePath} ${error.message ?? ''}`));
}


/** The route of the contract a recorded address belongs to, or `undefined`. */
function routeOf(path: string): keyof typeof routes | undefined {
  return (Object.keys(routes) as (keyof typeof routes)[]).find((route) => {
    let pattern = route.replace(/[.*+?^$()|[\]\\]/g, '\\$&');
    for (const parameter of routes[route].parameters) {
      pattern = pattern.replace(`{${parameter.name}}`, parameter.pattern.replace(/^\^|\$$/g, ''));
    }
    return new RegExp(`^${pattern}$`).test(path);
  });
}

/** The writing route of the contract a recorded address belongs to, or `undefined`. */
function writeRouteOf(path: string): keyof typeof writes | undefined {
  return (Object.keys(writes) as (keyof typeof writes)[]).find((route) => {
    let pattern = route.replace(/[.*+?^$()|[\]\\]/g, '\\$&');
    for (const parameter of writes[route].parameters) {
      pattern = pattern.replace(`{${parameter.name}}`, parameter.pattern.replace(/^\^|\$$/g, ''));
    }
    return new RegExp(`^${pattern}$`).test(path);
  });
}

/** A recording, with what a flow adds to it: request bodies, the stream, the one field replaced. */
const flow = (set: string): FlowRecording => recording(set) as unknown as FlowRecording;

/** A data-plane key's text (F11 D-F11-8), other than the zeros a recording puts in its place. */
const KEY_TEXT = /fire_key_(?!0{64})[0-9a-f]{64}/;

const EXPECTED_SETS = [
  'beta-empty',
  'dash-refusals',
  'dash-served',
  'dash-settings',
  'dash-stream',
  'dash-usage',
  'edge-empty',
  'edge-live',
  'edge-planned',
  'edge-stopped',
  'edge-synced',
  'm5-rerun',
  'setup-elevated',
  'setup-first-run',
  'setup-refusals',
  'setup-rerun',
  'setup-undo'
];

describe('the recordings', () => {
  it('are the sets the tests rely on, each with its note', () => {
    expect(sets()).toEqual(EXPECTED_SETS);
    for (const set of EXPECTED_SETS) {
      expect(existsSync(`${folder(set)}NOTE.md`), `${set} has no NOTE.md`).toBe(true);
      const note = readFileSync(`${folder(set)}NOTE.md`, 'utf8');
      const recorded = recording(set);
      // A note names the commit of the Fire that was recorded, where one answered.
      if (recorded.fire !== null) expect(note, `${set}/NOTE.md does not name the commit`).toContain(recorded.fire.commit);
    }
  });

  it('list every file they hold, and hold every file they list', () => {
    for (const set of EXPECTED_SETS) {
      const recorded = flow(set);
      const listed = [
        ...recorded.exchanges.flatMap((one) => [one.file, ...(one.body_file === undefined || one.body_file === null ? [] : [one.body_file])]),
        ...(recorded.stream === undefined || recorded.stream === null ? [] : [recorded.stream.file])
      ].sort();
      const held = readdirSync(folder(set))
        .filter((name) => name !== 'NOTE.md' && name !== 'recording.json')
        .sort();
      expect(held, set).toEqual(listed);
    }
  });

  it('hold no token of any kind', () => {
    for (const set of EXPECTED_SETS) {
      for (const name of readdirSync(folder(set))) {
        const body = readFileSync(`${folder(set)}${name}`, 'latin1');
        expect(/fire_(adm|lch|ses)_[0-9a-f]/.test(body), `${set}/${name}`).toBe(false);
        // A key made while recording is in no fixture: its text is replaced by zeros of its shape (D-F13-52).
        expect(KEY_TEXT.test(body), `${set}/${name}`).toBe(false);
      }
    }
  });

  const all: [string, Exchange][] = EXPECTED_SETS.flatMap((set) =>
    recording(set).exchanges.map((one): [string, Exchange] => [set, one])
  );

  it.each(all.filter(([, one]) => one.method === 'GET' && one.status === 200 && one.content_type?.startsWith('application/json') === true))(
    '%s: a served document fits the schema of its route (%o)',
    (set, one) => {
      // A route is known by its path; what is asked of it comes after the question mark.
      const route = routeOf(one.path.split('?')[0] ?? '');
      expect(route, `${one.path} is not a route of the contract`).toBeDefined();
      const schema = route === undefined ? null : routes[route].schema;
      expect(schema, `${one.path} has no schema`).not.toBeNull();
      // Every member the contract requires is in every body: the sets are recorded again when
      // the contract gains one (spec F02, D-F02-65), and nothing is let through for being new.
      expect(validator(schema ?? '')(JSON.parse(text(set, one.name)))).toEqual([]);
    }
  );

  const commands = all.filter(([, one]) => one.method === 'POST' && one.to === 'forwarder' && writeRouteOf(one.path) !== undefined);

  it('name the one field they replace, for every key they made (D-F13-52, A-F13-31)', () => {
    for (const [set, one] of commands.filter(([, command]) => writeRouteOf(command.path) === '/fire/v1/keys' && command.status === 201)) {
      const made = JSON.parse(text(set, one.name)) as { key: string };
      expect(made.key, `${set}/${one.file}`).toMatch(/^fire_key_0{64}$/);
      expect(flow(set).replaced ?? [], set).toContainEqual({ exchange: one.name, field: 'key', with: 'zeros of the same shape' });
    }
  });

  it('hold command bodies and answers that fit the schemas of their routes (A-F13-31)', () => {
    for (const [set, one] of commands) {
      const route = writeRouteOf(one.path) as keyof typeof writes;
      const declared = writes[route] as { body: string | null; answer?: string | null; answers: readonly number[] };
      const exchanged = one as Exchange & { body_file?: string | null };
      if (declared.body !== null) {
        expect(exchanged.body_file, `${set}: ${exchanged.path} was recorded without its body`).toBeTruthy();
        const sent: unknown = JSON.parse(readFileSync(`${folder(set)}${exchanged.body_file ?? ''}`, 'utf8'));
        expect(validator(declared.body)(sent), `${set}/${exchanged.body_file ?? ''}`).toEqual([]);
      }
      if (declared.answers.includes(exchanged.status) && declared.answer !== null && declared.answer !== undefined) {
        expect(validator(declared.answer)(JSON.parse(text(set, exchanged.name))), `${set}/${exchanged.file}`).toEqual([]);
      }
    }
  });

  it.each(all.filter(([, one]) => one.status >= 400 && one.content_type?.startsWith('application/json') === true))(
    "%s: a refusal is Fire's error document or the forwarder's own (%o)",
    (set, one) => {
      const body: unknown = JSON.parse(text(set, one.name));
      if (isForwarderDocument(body)) {
        expect(one.to).toBe('forwarder');
        return;
      }
      expect(validator('ErrorDocument')(body)).toEqual([]);
    }
  );

  it('hold a review, a ranking and a class for the runs and the questions the tests draw', () => {
    const planned = recording('edge-planned').exchanges;
    const named = (pattern: RegExp): number => planned.filter((one) => one.status === 200 && pattern.test(one.name)).length;
    expect(named(/^run-\d+\.review$/)).toBe(named(/^run-\d+$/));
    expect(named(/^run-\d+\.review$/)).toBeGreaterThanOrEqual(5);
    expect(named(/^judged-(fastest|faster|balanced|smarter|smartest)$/)).toBe(5);
    expect(named(/^machine-class$/)).toBe(1);
    expect(exchange('edge-planned', 'judged-unknown-model').status).toBe(404);
    expect(exchange('edge-planned', 'judged-unknown-intent').status).toBe(400);
    // A recording never says where on a person's machine anything is kept.
    for (const set of EXPECTED_SETS) {
      for (const one of recording(set).exchanges) {
        expect(/[\\/]Users[\\/]/i.test(text(set, one.name)), `${set}/${one.file}`).toBe(false);
        for (const [, path] of text(set, one.name).matchAll(/"path":("(?:[^"\\]|\\.)*machine(?:\\\\|\/)profile\.json")/g)) {
          expect(path, `${set}/${one.file}`).toBe(JSON.stringify('C:\\fire\\state\\machine\\profile.json'));
        }
      }
    }
  });

  it('hold a stream whose first bytes are the hello event', () => {
    for (const set of ['edge-empty', 'edge-synced', 'edge-planned', 'edge-live', 'beta-empty']) {
      expect(exchange(set, 'events').content_type?.startsWith('text/event-stream')).toBe(true);
      expect(text(set, 'events').startsWith('event: hello\ndata: {')).toBe(true);
    }
  });
});
