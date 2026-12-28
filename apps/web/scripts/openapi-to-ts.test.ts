// SPDX-License-Identifier: Apache-2.0
// The contract in: the generated files are what the server's document says today, and the
// generator stops rather than guess (spec F13, A-F13-3).

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { generate, UnknownConstruct } from './openapi-to-ts.ts';

const SOURCE = 'crates/fire-server/openapi/fire-v1.json';
const at = (path: string): string => fileURLToPath(new URL(path, import.meta.url));
const openapi = (): Record<string, unknown> =>
  JSON.parse(readFileSync(at(`../../../${SOURCE}`), 'utf8')) as Record<string, unknown>;

/** A small document of the right version, with one schema to try a construct on. */
function documentWith(schema: unknown): unknown {
  return { openapi: '3.1.0', paths: {}, components: { schemas: { Tried: schema } } };
}

describe('the generated files', () => {
  it('are what the generator makes of the document today, byte for byte', () => {
    const generated = generate(openapi(), SOURCE);
    // If this fails the contract changed: run `pnpm generate`, then read what changed.
    expect(readFileSync(at('../src/shared/api/fire-v1.gen.ts'), 'utf8')).toBe(generated.types);
    expect(readFileSync(at('../src/shared/api/vocabulary.gen.ts'), 'utf8')).toBe(generated.vocabulary);
  });

  it('carry every schema and every route that answers GET', () => {
    const document = openapi() as {
      paths: Record<string, Record<string, unknown>>;
      components: { schemas: Record<string, unknown> };
    };
    const { types } = generate(document, SOURCE);
    for (const name of Object.keys(document.components.schemas)) {
      expect(types).toContain(`export type ${name} = `);
    }
    for (const [path, item] of Object.entries(document.paths)) {
      // The model endpoint is no route of the page's (spec F11 §11.1).
      if (path.startsWith('/v1/')) continue;
      if ('get' in item) expect(types).toContain(`${JSON.stringify(path)}: {`);
      // Every route that answers POST but the two token routes is in the table of writes.
      const token = path === '/fire/v1/sessions' || path === '/fire/v1/launch-tokens';
      if ('post' in item && !token) expect(types).toContain(`  ${JSON.stringify(path)}: { body: `);
    }
  });

  it("keep a vocabulary's words in the server's order, each with the server's sentence", () => {
    const document = openapi() as { components: { schemas: Record<string, { oneOf?: { const: string; description: string }[] }> } };
    const intents = document.components.schemas['Intent']?.oneOf ?? [];
    expect(intents.length).toBeGreaterThan(0);
    const { vocabulary } = generate(document, SOURCE);
    // From `Intent` to the vocabulary that follows it, whichever that is.
    const start = vocabulary.indexOf('  Intent: [');
    const next = vocabulary.slice(start + 1).search(/\n  [A-Z][A-Za-z]*: \[/);
    const block = vocabulary.slice(start, start + 1 + next);
    const lines = block.split('\n').filter((line) => line.includes('word:'));
    expect(lines).toEqual(
      intents.map((one) => `    { word: ${JSON.stringify(one.const)}, means: ${JSON.stringify(one.description)} },`)
    );
  });
});

describe('the generator', () => {
  it('stops on a keyword it does not know, and names the schema', () => {
    const unknown = documentWith({ type: 'object', properties: { a: { type: 'string', contentEncoding: 'base64' } } });
    expect(() => generate(unknown, 'a test')).toThrow(UnknownConstruct);
    expect(() => generate(unknown, 'a test')).toThrow(/Tried\.a: the keyword `contentEncoding`/);
  });

  it('stops on a type it does not know, a reference to nothing, and a combinator it was not taught', () => {
    expect(() => generate(documentWith({ type: 'tuple' }), 'a test')).toThrow(/Tried: the type/);
    expect(() => generate(documentWith({ $ref: '#/components/schemas/Absent' }), 'a test')).toThrow(/not defined/);
    expect(() => generate(documentWith({ allOf: [{ type: 'string' }] }), 'a test')).toThrow(/the keyword `allOf`/);
    expect(() => generate(documentWith({ $ref: 'other.json#/x' }), 'a test')).toThrow(/the reference/);
  });

  it('describes a query by what each value may be, and stops on one that could be anything', () => {
    const route = (parameters: unknown[]): unknown => ({
      openapi: '3.1.0',
      paths: {
        '/x/{id}/judged': {
          get: {
            parameters: [{ in: 'path', name: 'id', required: true, schema: { type: 'string', pattern: '^[a-z]+$' } }, ...parameters],
            responses: { '200': { content: { 'application/json': { schema: { $ref: '#/components/schemas/Tried' } } } } }
          }
        }
      },
      components: {
        schemas: {
          Tried: { type: 'object', properties: {} },
          Word: { oneOf: [{ const: 'one', type: 'string' }, { const: 'two', type: 'string' }] }
        }
      }
    });
    const { types } = generate(
      route([
        { in: 'query', name: 'word', required: true, schema: { $ref: '#/components/schemas/Word' } },
        { in: 'query', name: 'only', required: false, schema: { type: 'string', pattern: '^[a-z]{1,8}$' } }
      ]),
      'a test'
    );
    expect(types).toContain('export interface Queries {\n  "/x/{id}/judged": { word: Word; only?: string };\n}');
    expect(types).toContain(
      'query: [{ name: "word", required: true, words: ["one","two"], pattern: null }, { name: "only", required: false, words: null, pattern: "^[a-z]{1,8}$" }] },'
    );
    expect(() => generate(route([{ in: 'query', name: 'free', schema: { type: 'string' } }]), 'a test')).toThrow(
      /neither a vocabulary nor a pattern/
    );
    expect(() => generate(route([{ in: 'query', name: 'open', schema: { $ref: '#/components/schemas/Tried' } }]), 'a test')).toThrow(
      /not a closed vocabulary/
    );
    expect(() => generate(route([{ in: 'header', name: 'x', schema: { type: 'string' } }]), 'a test')).toThrow(/a parameter in `header`/);
  });

  it('reads a choice among objects that share fields as the shared fields and one of the alternatives', () => {
    const { types } = generate(
      documentWith({
        type: 'object',
        required: ['seq'],
        properties: { seq: { type: 'integer' } },
        oneOf: [
          { type: 'object', required: ['type', 'state'], properties: { type: { const: 'entered', type: 'string' }, state: { type: 'string' } } },
          { type: 'object', required: ['type'], properties: { type: { const: 'ready', type: 'string' }, complete: { type: 'boolean' } } }
        ]
      }),
      'a test'
    );
    expect(types).toContain(
      'export type Tried = {\n  seq: number;\n} & ({\n  state: string;\n  type: "entered";\n} | {\n  complete?: boolean;\n  type: "ready";\n});'
    );
    // Shared fields beside a choice that is not among objects is something else, and is refused.
    expect(() =>
      generate(documentWith({ type: 'object', properties: { seq: { type: 'integer' } }, oneOf: [{ type: 'string' }] }), 'a test')
    ).toThrow(/not a choice among objects/);
  });

  it('reads an array described place by place as a tuple of exactly those places', () => {
    const tuple = { type: 'array', prefixItems: [{ type: ['string', 'null'] }, { type: 'integer' }], items: false };
    expect(generate(documentWith(tuple), 'a test').types).toContain('export type Tried = [string | null, number];');
    const counted = { type: ['array', 'null'], prefixItems: [{ type: 'string' }, { type: 'string' }], minItems: 2, maxItems: 2 };
    expect(generate(documentWith(counted), 'a test').types).toContain('export type Tried = [string, string] | null;');
    // Places and then anything after them is not a tuple, and is not guessed at.
    expect(() => generate(documentWith({ type: 'array', prefixItems: [{ type: 'string' }] }), 'a test')).toThrow(/more than its places/);
    expect(() =>
      generate(documentWith({ type: 'array', prefixItems: [{ type: 'string' }], items: { type: 'string' } }), 'a test')
    ).toThrow(/more than its places/);
  });

  it("names every fact of the machine profile by its path, with the document's own sentence", () => {
    const document = openapi() as { components: { schemas: Record<string, { properties: Record<string, { description?: string }> }> } };
    const { vocabulary } = generate(document, SOURCE);
    const sentence = document.components.schemas['MemoryFacts']?.properties['total_bytes']?.description;
    expect(sentence).toBeDefined();
    expect(vocabulary).toContain(`  "memory.total_bytes": ${JSON.stringify(sentence)},`);
    expect(vocabulary).toContain('  "cpu.cores.logical": ');
    // A list stands in a path as `[]`, and where a fact came from is not a fact.
    expect(vocabulary).toContain('  "storage[].free_bytes": ');
    expect(vocabulary).not.toContain('.sources');
  });

  describe('a writing route (D-F13-51, A-F13-33)', () => {
    const json = (name: string): unknown => ({ content: { 'application/json': { schema: { $ref: `#/components/schemas/${name}` } } } });
    const runId = { in: 'path', name: 'run_id', required: true, schema: { type: 'string', pattern: '^run_[0-9A-Z]{26}$' } };
    const idempotency = { in: 'header', name: 'Idempotency-Key', required: true, schema: { type: 'string', pattern: '^[A-Za-z0-9_-]{16,64}$' } };
    const refusal = { $ref: '#/components/responses/Refusal' };
    const writing = (paths: Record<string, unknown>): unknown => ({
      openapi: '3.1.0',
      paths,
      components: {
        schemas: {
          RunRequest: { type: 'object', required: ['intent'], properties: { intent: { type: 'string' } }, additionalProperties: false },
          RunRecord: { type: 'object', properties: { run_id: { type: 'string' } } },
          Operation: { type: 'object', properties: { op_id: { type: 'string' } } },
          Session: { type: 'object', properties: { session_token: { type: 'string' } } }
        },
        responses: { Refusal: { description: 'A refusal.' } }
      }
    });
    const routes = {
      '/fire/v1/runs': {
        post: {
          summary: 'Plans a new run.',
          parameters: [idempotency],
          requestBody: { required: true, ...(json('RunRequest') as object) },
          responses: { '200': json('RunRecord'), '202': json('RunRecord'), '409': refusal, default: refusal }
        }
      },
      '/fire/v1/kb/sync': { post: { responses: { '202': json('Operation'), default: refusal } } },
      '/fire/v1/runs/{run_id}/cancel': { post: { parameters: [runId], responses: { '200': json('RunRecord'), default: refusal } } },
      '/fire/v1/sessions': { post: { responses: { '201': json('Session'), default: refusal } } }
    };

    it('gets its body type, its answer, its idempotency key and its path parameters', () => {
      const { types } = generate(writing(routes), 'a test');
      expect(types).toContain('export interface Writes {\n  "/fire/v1/kb/sync": { body: null; answer: Operation };\n');
      expect(types).toContain('  /** Plans a new run. */\n  "/fire/v1/runs": { body: RunRequest; answer: RunRecord };\n');
      expect(types).toContain(
        '  "/fire/v1/runs": { body: "RunRequest", answer: "RunRecord", answers: [200, 202], idempotencyKey: { required: true, pattern: "^[A-Za-z0-9_-]{16,64}$" }, parameters: [] },'
      );
      expect(types).toContain(
        '  "/fire/v1/runs/{run_id}/cancel": { body: null, answer: "RunRecord", answers: [200], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-9A-Z]{26}$" }] },'
      );
    });

    it('leaves out the two token routes, which the page never sends to through the client', () => {
      const { types } = generate(writing(routes), 'a test');
      expect(types).not.toContain('"/fire/v1/sessions"');
      expect(types).toContain('export type WritingRoute = keyof typeof writes;');
    });

    it('leaves the routes that answer GET as they were', () => {
      const plain = generate(writing({ ...routes, '/fire/v1/runs/{run_id}': { get: { parameters: [runId], responses: { '200': json('RunRecord') } } } }), 'a test');
      expect(plain.types).toContain('export interface Routes {\n  "/fire/v1/runs/{run_id}": RunRecord;\n}');
    });

    it('stops on a body that is not a closed JSON document, a header it does not know, and an answer it was not taught', () => {
      const runs = (post: Record<string, unknown>): unknown => writing({ '/fire/v1/runs': { post: { responses: { '202': json('RunRecord') }, ...post } } });
      expect(() => generate(runs({ requestBody: { required: true, content: { 'text/plain': { schema: { type: 'string' } } } } }), 'a test')).toThrow(
        /\/fire\/v1\/runs: a body that is not one JSON document/
      );
      expect(() => generate(runs({ requestBody: { required: true, content: { 'application/json': { schema: { type: 'object' } } } } }), 'a test')).toThrow(
        /a body that is not a named schema/
      );
      expect(() => generate(runs({ requestBody: { required: false, ...(json('RunRequest') as object) } }), 'a test')).toThrow(/a body that may be left out/);
      expect(() => generate(runs({ parameters: [{ in: 'header', name: 'X-Other', schema: { type: 'string', pattern: '^a$' } }] }), 'a test')).toThrow(
        /the header `X-Other`/
      );
      expect(() => generate(runs({ parameters: [{ in: 'query', name: 'q', schema: { type: 'string', pattern: '^a$' } }] }), 'a test')).toThrow(
        /a parameter in `query` on a writing route/
      );
      expect(() => generate(runs({ responses: { '204': { description: 'nothing' } } }), 'a test')).toThrow(/the answer `204`/);
      expect(() => generate(runs({ responses: { default: refusal } }), 'a test')).toThrow(/no answer that is a document/);
    });
  });

  it('stops on a version of OpenAPI it was not written for', () => {
    expect(() => generate({ openapi: '3.0.3', paths: {}, components: { schemas: {} } }, 'a test')).toThrow(/3\.1/);
  });

  it('makes of each construct the document uses what the plan says it makes', () => {
    const { types } = generate(
      documentWith({
        type: 'object',
        required: ['must', 'pair'],
        properties: {
          must: { type: 'string', description: 'A sentence.' },
          may: { type: ['integer', 'null'], format: 'uint64', minimum: 0 },
          pair: { type: 'array', items: { type: 'integer' }, minItems: 2, maxItems: 2 },
          list: { type: 'array', items: { $ref: '#/components/schemas/Tried' } },
          word: { oneOf: [{ const: 'a', type: 'string' }, { const: 'b', type: 'string' }] },
          other: { anyOf: [{ $ref: '#/components/schemas/Tried' }, { type: 'null' }] },
          open: { type: 'object', additionalProperties: true },
          self: { $ref: '#' }
        },
        additionalProperties: true
      }),
      'a test'
    );
    expect(types).toContain('  /** A sentence. */\n  must: string;');
    expect(types).toContain('  may?: number | null;');
    expect(types).toContain('  pair: [number, number];');
    expect(types).toContain('  list?: Tried[];');
    expect(types).toContain('  word?: "a" | "b";');
    expect(types).toContain('  other?: Tried | null;');
    expect(types).toContain('  self?: Tried;');
    expect(types).toContain('  [name: string]: unknown;');
  });
});
