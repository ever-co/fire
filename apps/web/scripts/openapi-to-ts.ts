// SPDX-License-Identifier: Apache-2.0
// The generator behind `src/shared/api/*.gen.ts` (spec F13, D-F13-3).
//
// It turns the server's OpenAPI document into TypeScript types and into a table of the closed
// vocabularies with the server's own sentence for every word. It knows exactly the constructs
// that document uses and **stops** on any other: a generator that turned something it did not
// understand into `unknown` would let a guess through the type check.

/** A JSON value, as the document holds it. */
type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type JsonObject = { [key: string]: Json };

/** What `generate` returns: the two files' text. */
export interface Generated {
  types: string;
  vocabulary: string;
}

/** Thrown when the document holds something this generator was not written for. */
export class UnknownConstruct extends Error {
  constructor(where: string, what: string) {
    super(`${where}: ${what}. The generator stops rather than guess; teach it the construct.`);
    this.name = 'UnknownConstruct';
  }
}

const REF_PREFIX = '#/components/schemas/';

/** The one header a writing route may take (F12 D-F12-61). */
const IDEMPOTENCY_KEY = 'Idempotency-Key';
/** The answers that are a document: done, made, and asked (F12 D-F12-62). */
const SUCCESSES = new Set(['200', '201', '202']);
/**
 * The two routes that hand out a credential (F12 D-F12-14). They answer `POST` like a writing
 * route and are not one: they are left out of the table of writes, so the client cannot send to
 * them and the built page does not name them; `session.ts` presents a launch token itself, and
 * the forwarder refuses both (D-F13-31, D-F13-66).
 */
const TOKEN_ROUTES = new Set(['/fire/v1/launch-tokens', '/fire/v1/sessions']);

/** Keywords that say something about a value without changing its TypeScript type. */
const ANNOTATIONS = new Set([
  'description',
  'default',
  'format',
  'minimum',
  'maximum',
  'pattern',
  'maxLength',
  'minItems',
  'maxItems'
]);

/**
 * Keywords that narrow which objects are valid without changing an object's shape. A member of
 * `oneOf` that holds only these is a constraint on the object beside it, not an alternative.
 */
const NARROWING = new Set(['required', 'maxProperties', 'minProperties', 'not']);

const PRIMITIVES: Record<string, string> = {
  string: 'string',
  integer: 'number',
  number: 'number',
  boolean: 'boolean',
  null: 'null'
};

function isObject(value: Json | undefined): value is JsonObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function object(value: Json | undefined, where: string): JsonObject {
  if (!isObject(value)) throw new UnknownConstruct(where, 'expected an object');
  return value;
}

function strings(value: Json | undefined, where: string): string[] {
  if (value === undefined) return [];
  if (!Array.isArray(value) || value.some((item) => typeof item !== 'string')) {
    throw new UnknownConstruct(where, 'expected a list of strings');
  }
  return value as string[];
}

function isIdentifier(name: string): boolean {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name);
}

function comment(text: Json | undefined, indent: string): string {
  if (typeof text !== 'string' || text.trim() === '') return '';
  const lines = text
    .trim()
    .split('\n')
    .map((line) => line.replaceAll('*/', '*\\/').trimEnd());
  if (lines.length === 1) return `${indent}/** ${lines[0]} */\n`;
  return `${indent}/**\n${lines.map((line) => `${indent} * ${line}`.trimEnd()).join('\n')}\n${indent} */\n`;
}

function union(parts: string[]): string {
  const unique = [...new Set(parts)];
  if (unique.length === 1) return unique[0] as string;
  return unique.map((part) => (part.includes('=>') ? `(${part})` : part)).join(' | ');
}

class Generator {
  private readonly document: JsonObject;
  private readonly schemas: JsonObject;

  constructor(document: JsonObject) {
    this.document = document;
    const components = object(document['components'], 'components');
    this.schemas = object(components['schemas'], 'components.schemas');
  }

  /** The TypeScript type of one schema. `self` is the component the schema is part of. */
  type(schema: Json | undefined, where: string, self: string, indent: string): string {
    const node = object(schema, where);
    const keys = Object.keys(node);

    if ('$ref' in node) {
      for (const key of keys) {
        if (key !== '$ref' && !ANNOTATIONS.has(key)) {
          throw new UnknownConstruct(where, `\`${key}\` beside a \`$ref\``);
        }
      }
      return this.reference(node['$ref'], where, self);
    }
    if ('const' in node) {
      this.only(node, where, ['const', 'type']);
      return JSON.stringify(node['const']);
    }
    if ('enum' in node) {
      this.only(node, where, ['enum', 'type']);
      if (!Array.isArray(node['enum'])) throw new UnknownConstruct(where, '`enum` is not a list');
      return union(node['enum'].map((value) => JSON.stringify(value)));
    }

    const alternatives = 'oneOf' in node ? 'oneOf' : 'anyOf' in node ? 'anyOf' : undefined;
    if (alternatives !== undefined) {
      const members = node[alternatives];
      if (!Array.isArray(members)) throw new UnknownConstruct(where, `\`${alternatives}\` is not a list`);
      const narrowing = members.every(
        (member) => isObject(member) && Object.keys(member).every((key) => NARROWING.has(key))
      );
      if (!narrowing) {
        const choice = union(
          members.map((member, index) => this.type(member, `${where}.${alternatives}[${index}]`, self, indent))
        );
        if (!('properties' in node)) {
          this.only(node, where, [alternatives]);
          return choice;
        }
        // A choice among objects that also share fields, as a tagged union with common fields is
        // written: the shared fields, and one of the alternatives.
        if (node['type'] !== 'object' || !members.every((member) => isObject(member) && member['type'] === 'object')) {
          throw new UnknownConstruct(where, `\`${alternatives}\` beside \`properties\` on something that is not a choice among objects`);
        }
        const shared: JsonObject = Object.fromEntries(Object.entries(node).filter(([key]) => key !== alternatives));
        return `${this.objectType(shared, where, self, indent, undefined)} & (${choice})`;
      }
      // Constraints on the object described beside them: the shape is the object's.
      if (node['type'] !== 'object') {
        throw new UnknownConstruct(where, `\`${alternatives}\` of constraints on something that is not an object`);
      }
    }

    const type = node['type'];
    if (Array.isArray(type)) {
      return union(
        type.map((one) => {
          const single: JsonObject = { ...node, type: one };
          if (one === 'null') return 'null';
          return this.type(single, where, self, indent);
        })
      );
    }
    if (type === undefined) {
      // No type and no combinator: any JSON value, which is what the contract says.
      this.only(node, where, []);
      return 'unknown';
    }
    if (type === 'object') return this.objectType(node, where, self, indent, alternatives);
    if (type === 'array') {
      if ('prefixItems' in node) {
        // An array described place by place: a tuple of exactly those places, and nothing after.
        this.only(node, where, ['type', 'prefixItems', 'items']);
        const places = node['prefixItems'];
        if (!Array.isArray(places) || places.length < 1 || places.length > 8) {
          throw new UnknownConstruct(where, '`prefixItems` that is not a short list');
        }
        const closed = node['items'] === false || (node['minItems'] === places.length && node['maxItems'] === places.length);
        if (!closed || (node['items'] !== undefined && node['items'] !== false)) {
          throw new UnknownConstruct(where, '`prefixItems` on an array that may hold more than its places');
        }
        return `[${places.map((place, index) => this.type(place, `${where}.prefixItems[${index}]`, self, indent)).join(', ')}]`;
      }
      this.only(node, where, ['type', 'items']);
      const items = 'items' in node ? this.type(node['items'], `${where}.items`, self, indent) : 'unknown';
      const fixed = node['minItems'] !== undefined && node['minItems'] === node['maxItems'];
      if (fixed) {
        const length = node['minItems'];
        if (typeof length !== 'number' || length < 1 || length > 8) {
          throw new UnknownConstruct(where, 'a fixed length that is not a small number');
        }
        return `[${Array.from({ length }, () => items).join(', ')}]`;
      }
      return items.includes(' ') ? `(${items})[]` : `${items}[]`;
    }
    if (typeof type === 'string' && type in PRIMITIVES) {
      this.only(node, where, ['type']);
      return PRIMITIVES[type] as string;
    }
    throw new UnknownConstruct(where, `the type \`${JSON.stringify(type)}\``);
  }

  private objectType(
    node: JsonObject,
    where: string,
    self: string,
    indent: string,
    alternatives: string | undefined
  ): string {
    const allowed = ['type', 'properties', 'required', 'additionalProperties'];
    if (alternatives !== undefined) allowed.push(alternatives);
    this.only(node, where, allowed);

    const properties = 'properties' in node ? object(node['properties'], `${where}.properties`) : {};
    const required = new Set(strings(node['required'], `${where}.required`));
    for (const name of required) {
      if (!(name in properties)) {
        throw new UnknownConstruct(where, `\`${name}\` is required and not described`);
      }
    }
    const inner = `${indent}  `;
    const lines: string[] = [];
    for (const name of Object.keys(properties).sort()) {
      const property = properties[name];
      const key = isIdentifier(name) ? name : JSON.stringify(name);
      const optional = required.has(name) ? '' : '?';
      const described = isObject(property) ? comment(property['description'], inner) : '';
      lines.push(`${described}${inner}${key}${optional}: ${this.type(property, `${where}.${name}`, self, inner)};`);
    }
    const additional = node['additionalProperties'];
    if (additional === true) {
      lines.push(`${inner}[name: string]: unknown;`);
    } else if (isObject(additional)) {
      if (lines.length > 0) {
        throw new UnknownConstruct(where, 'named properties beside typed additional ones');
      }
      lines.push(`${inner}[name: string]: ${this.type(additional, `${where}.additionalProperties`, self, inner)};`);
    } else if (additional !== undefined && additional !== false) {
      throw new UnknownConstruct(where, '`additionalProperties` is neither a flag nor a schema');
    }
    if (lines.length === 0) return '{ [name: string]: unknown }';
    return `{\n${lines.join('\n')}\n${indent}}`;
  }

  private reference(target: Json | undefined, where: string, self: string): string {
    if (typeof target !== 'string') throw new UnknownConstruct(where, 'a `$ref` that is not a string');
    // A schema generated on its own names itself as `#`. Inside this document that address is
    // the whole document, which is not what was meant: it is read as the schema it stands in.
    if (target === '#') return self;
    if (!target.startsWith(REF_PREFIX)) throw new UnknownConstruct(where, `the reference \`${target}\``);
    const name = target.slice(REF_PREFIX.length);
    if (!(name in this.schemas)) throw new UnknownConstruct(where, `a reference to \`${name}\`, which is not defined`);
    return name;
  }

  private only(node: JsonObject, where: string, structural: string[]): void {
    for (const key of Object.keys(node)) {
      if (!structural.includes(key) && !ANNOTATIONS.has(key)) {
        throw new UnknownConstruct(where, `the keyword \`${key}\``);
      }
    }
  }

  /** Every schema as an exported type. */
  schemaTypes(): string {
    const out: string[] = [];
    for (const name of Object.keys(this.schemas).sort()) {
      if (!isIdentifier(name)) throw new UnknownConstruct(name, 'a schema name that is not an identifier');
      const schema = object(this.schemas[name], name);
      out.push(`${comment(schema['description'], '')}export type ${name} = ${this.type(schema, name, name, '')};\n`);
    }
    return out.join('\n');
  }

  /** The words of a closed vocabulary, or `undefined` when the schema is not one. */
  private words(name: string): string[] | undefined {
    const members = object(this.schemas[name], name)['oneOf'];
    if (!Array.isArray(members) || members.length === 0) return undefined;
    const words: string[] = [];
    for (const member of members) {
      if (!isObject(member) || typeof member['const'] !== 'string') return undefined;
      words.push(member['const']);
    }
    return words;
  }

  /**
   * One query parameter of a route: its name, whether it is needed, and what a value may be —
   * a word of a closed vocabulary, or a string that matches a pattern. A parameter that could
   * hold anything is not one this generator will describe.
   */
  private query(one: JsonObject, path: string): { table: string; type: string } {
    const name = one['name'];
    if (typeof name !== 'string' || !isIdentifier(name)) {
      throw new UnknownConstruct(path, 'a query parameter whose name is not an identifier');
    }
    const required = one['required'] === true;
    const schema = object(one['schema'], `${path}.parameters.${name}.schema`);
    let words: string[] | null = null;
    let pattern: string | null = null;
    let type: string;
    if ('$ref' in schema) {
      type = this.reference(schema['$ref'], `${path}.parameters.${name}`, '');
      words = this.words(type) ?? null;
      if (words === null) throw new UnknownConstruct(path, `the query parameter \`${name}\` is not a closed vocabulary`);
    } else if (schema['type'] === 'string' && typeof schema['pattern'] === 'string') {
      this.only(schema, `${path}.parameters.${name}`, ['type']);
      pattern = schema['pattern'];
      type = 'string';
    } else {
      throw new UnknownConstruct(path, `the query parameter \`${name}\` has neither a vocabulary nor a pattern`);
    }
    return {
      table: `{ name: ${JSON.stringify(name)}, required: ${String(required)}, words: ${JSON.stringify(words)}, pattern: ${JSON.stringify(pattern)} }`,
      type: `${name}${required ? '' : '?'}: ${type}`
    };
  }

  /** The routes that answer `GET`, with what each returns and the parameters of its path and query. */
  routes(): { types: string; table: string; queries: string } {
    const paths = object(this.document['paths'], 'paths');
    const types: string[] = [];
    const table: string[] = [];
    const queries: string[] = [];
    for (const path of Object.keys(paths).sort()) {
      // The model endpoint is no route of the page's: its key is not the page's token, and its
      // bodies are the engines' (spec F11 §11.1, F12 `AR-F12-M6-5`).
      if (path.startsWith('/v1/')) continue;
      const item = object(paths[path], path);
      if (!('get' in item)) continue;
      const operation = object(item['get'], `${path}.get`);
      const responses = object(operation['responses'], `${path}.get.responses`);
      const ok = object(responses['200'], `${path}.get.responses.200`);
      const content = object(ok['content'], `${path}.get.responses.200.content`);
      const kinds = Object.keys(content);
      if (kinds.length !== 1) throw new UnknownConstruct(path, 'a response with more than one content type');
      const kind = kinds[0] as string;
      const media = object(content[kind], `${path}.${kind}`);
      const where = `${path}.get.responses.200`;

      const parameters: string[] = [];
      const query: { table: string; type: string }[] = [];
      const declared = operation['parameters'];
      if (declared !== undefined && !Array.isArray(declared)) {
        throw new UnknownConstruct(path, '`parameters` is not a list');
      }
      for (const parameter of declared ?? []) {
        const one = object(parameter, `${path}.parameters`);
        if (one['in'] === 'query') {
          query.push(this.query(one, path));
          continue;
        }
        if (one['in'] !== 'path') {
          throw new UnknownConstruct(path, `a parameter in \`${String(one['in'])}\``);
        }
        parameters.push(this.pathParameter(one, path));
      }
      const placeholders = [...path.matchAll(/\{([^}]+)\}/g)].map((match) => match[1]);
      if (placeholders.length !== parameters.length) {
        throw new UnknownConstruct(path, 'placeholders and declared parameters that do not match');
      }

      const schema = object(media['schema'], `${where}.schema`);
      let returns: string;
      let schemaName: string | null = null;
      if (kind === 'application/json') {
        returns = this.type(schema, where, '', '  ');
        if ('$ref' in schema) schemaName = returns;
      } else if (
        kind === 'text/event-stream' ||
        kind === 'application/x-ndjson' ||
        kind.startsWith('text/plain;')
      ) {
        // Read as a stream or as text, never as one document (spec F18: the scrapers' format,
        // the cursor feed's JSON lines).
        returns = 'never';
      } else {
        throw new UnknownConstruct(path, `the content type \`${kind}\``);
      }
      if (kind === 'application/json') {
        types.push(`${comment(operation['description'] ?? operation['summary'], '  ')}  ${JSON.stringify(path)}: ${returns};`);
      }
      table.push(
        `  ${JSON.stringify(path)}: { content: ${JSON.stringify(kind)}, schema: ${JSON.stringify(schemaName)}, parameters: [${parameters.join(', ')}], query: [${query.map((one) => one.table).join(', ')}] },`
      );
      if (query.length > 0) {
        queries.push(`  ${JSON.stringify(path)}: { ${query.map((one) => one.type).join('; ')} };`);
      }
    }
    return { types: types.join('\n'), table: table.join('\n'), queries: queries.join('\n') };
  }

  /** A path parameter: its name and the server's own pattern for a value of it. */
  private pathParameter(one: JsonObject, path: string): string {
    const schema = object(one['schema'], `${path}.parameters.schema`);
    if (typeof one['name'] !== 'string' || typeof schema['pattern'] !== 'string') {
      throw new UnknownConstruct(path, 'a path parameter without a name and a pattern');
    }
    return `{ name: ${JSON.stringify(one['name'])}, pattern: ${JSON.stringify(schema['pattern'])} }`;
  }

  /**
   * The routes that answer `POST` (D-F13-51): the body each takes — a named, closed schema, or
   * none — the documents it may answer with, the idempotency key it needs, and the parameters of
   * its path. A refusal is the error document every route shares, so only a success is read.
   */
  writes(): { types: string; table: string } {
    const paths = object(this.document['paths'], 'paths');
    const types: string[] = [];
    const table: string[] = [];
    for (const path of Object.keys(paths).sort()) {
      // The model endpoint is no route of the page's: its key is not the page's token, and its
      // bodies are the engines' (spec F11 §11.1, F12 `AR-F12-M6-5`).
      if (path.startsWith('/v1/')) continue;
      const item = object(paths[path], path);
      if (!('post' in item) || TOKEN_ROUTES.has(path)) continue;
      const operation = object(item['post'], `${path}.post`);

      let body = 'null';
      let bodySchema: string | null = null;
      if ('requestBody' in operation) {
        const requested = object(operation['requestBody'], `${path}.post.requestBody`);
        this.only(requested, path, ['required', 'content']);
        if (requested['required'] !== true) throw new UnknownConstruct(path, 'a body that may be left out');
        const content = object(requested['content'], `${path}.post.requestBody.content`);
        if (Object.keys(content).join() !== 'application/json') throw new UnknownConstruct(path, 'a body that is not one JSON document');
        const schema = object(object(content['application/json'], path)['schema'], `${path}.post.requestBody.schema`);
        if (!('$ref' in schema)) throw new UnknownConstruct(path, 'a body that is not a named schema');
        body = this.reference(schema['$ref'], `${path}.post.requestBody`, '');
        bodySchema = body;
      }

      const parameters: string[] = [];
      let idempotency = 'null';
      const declared = operation['parameters'];
      if (declared !== undefined && !Array.isArray(declared)) throw new UnknownConstruct(path, '`parameters` is not a list');
      for (const parameter of declared ?? []) {
        const one = object(parameter, `${path}.parameters`);
        if (one['in'] === 'path') {
          parameters.push(this.pathParameter(one, path));
        } else if (one['in'] === 'header') {
          const schema = object(one['schema'], `${path}.parameters.schema`);
          if (one['name'] !== IDEMPOTENCY_KEY) throw new UnknownConstruct(path, `the header \`${String(one['name'])}\``);
          if (schema['type'] !== 'string' || typeof schema['pattern'] !== 'string') {
            throw new UnknownConstruct(path, 'an idempotency key without a pattern');
          }
          idempotency = `{ required: ${String(one['required'] === true)}, pattern: ${JSON.stringify(schema['pattern'])} }`;
        } else {
          throw new UnknownConstruct(path, `a parameter in \`${String(one['in'])}\` on a writing route`);
        }
      }
      const placeholders = [...path.matchAll(/\{([^}]+)\}/g)].map((match) => match[1]);
      if (placeholders.length !== parameters.length) throw new UnknownConstruct(path, 'placeholders and declared parameters that do not match');

      const responses = object(operation['responses'], `${path}.post.responses`);
      const answers: number[] = [];
      const answered: string[] = [];
      for (const status of Object.keys(responses).sort()) {
        if (status === 'default' || /^[45]\d\d$/.test(status)) continue;
        if (!SUCCESSES.has(status)) throw new UnknownConstruct(path, `the answer \`${status}\``);
        const content = object(object(responses[status], `${path}.post.responses.${status}`)['content'], `${path}.post.responses.${status}.content`);
        if (Object.keys(content).join() !== 'application/json') {
          throw new UnknownConstruct(path, `an answer \`${status}\` that is not one JSON document`);
        }
        answered.push(this.type(object(content['application/json'], path)['schema'], `${path}.post.responses.${status}`, '', '  '));
        answers.push(Number(status));
      }
      if (answers.length === 0) throw new UnknownConstruct(path, 'no answer that is a document');
      // The schema every answer that is a document has, when they share one: what a recorded answer is checked against.
      const named = [...new Set(answered)];
      const answerSchema = named.length === 1 && named[0] !== undefined && named[0] in this.schemas ? named[0] : null;

      types.push(`${comment(operation['description'] ?? operation['summary'], '  ')}  ${JSON.stringify(path)}: { body: ${body}; answer: ${union(answered)} };`);
      table.push(
        `  ${JSON.stringify(path)}: { body: ${JSON.stringify(bodySchema)}, answer: ${JSON.stringify(answerSchema)}, answers: [${answers.join(', ')}], idempotencyKey: ${idempotency}, parameters: [${parameters.join(', ')}] },`
      );
    }
    return { types: types.join('\n'), table: table.join('\n') };
  }

  /** Every closed vocabulary: a schema that is a choice among words. */
  vocabulary(): string {
    const out: string[] = [];
    for (const name of Object.keys(this.schemas).sort()) {
      const schema = object(this.schemas[name], name);
      const members = schema['oneOf'];
      if (!Array.isArray(members)) continue;
      const words: string[] = [];
      let closed = members.length > 0;
      for (const member of members) {
        if (!isObject(member) || typeof member['const'] !== 'string') {
          closed = false;
          break;
        }
        const means = typeof member['description'] === 'string' ? member['description'].trim() : '';
        words.push(`    { word: ${JSON.stringify(member['const'])}, means: ${JSON.stringify(means)} },`);
      }
      if (!closed) continue;
      out.push(`  ${name}: [\n${words.join('\n')}\n  ],`);
    }
    return out.join('\n');
  }

  /**
   * The facts of the machine profile, by their path, each with the document's own sentence for
   * it: what a minimum or a rule is written against, described by the schema that defines the
   * fact. A list stands in a path as `[]`.
   */
  facts(): string {
    const out = new Map<string, string>();
    const sentence = (schema: JsonObject, inherited: string): string =>
      typeof schema['description'] === 'string' ? schema['description'].replace(/\s+/g, ' ').trim() : inherited;
    const resolve = (schema: Json | undefined): JsonObject | undefined => {
      if (!isObject(schema)) return undefined;
      const target = schema['$ref'];
      if (typeof target === 'string' && target.startsWith(REF_PREFIX)) return resolve(this.schemas[target.slice(REF_PREFIX.length)]);
      return schema;
    };
    const walk = (schema: Json | undefined, path: string, inherited: string, depth: number): void => {
      if (!isObject(schema) || depth > 8) return;
      const described = sentence(schema, inherited);
      if ('$ref' in schema) {
        walk(resolve(schema), path, described, depth + 1);
        return;
      }
      const alternatives = schema['anyOf'] ?? schema['oneOf'];
      if (Array.isArray(alternatives) && !('properties' in schema)) {
        // "This or nothing" is the thing itself; a choice among words is a fact of its own.
        const real = alternatives.filter((one) => isObject(one) && one['type'] !== 'null' && !('const' in one));
        if (real.length === 1) walk(real[0], path, described, depth + 1);
        else out.set(path, described);
        return;
      }
      const properties = schema['properties'];
      if (isObject(properties)) {
        for (const name of Object.keys(properties)) {
          // Where each fact came from is about the facts, not one of them.
          if (name === 'sources') continue;
          walk(properties[name], path === '' ? name : `${path}.${name}`, '', depth + 1);
        }
        return;
      }
      const item = resolve(schema['items']);
      if (item !== undefined && isObject(item['properties'])) {
        walk(item, `${path}[]`, described, depth + 1);
        return;
      }
      if (path !== '') out.set(path, described);
    };
    walk(this.schemas['MachineProfile'], '', '', 0);
    return [...out.keys()]
      .sort()
      .filter((path) => out.get(path) !== '')
      .map((path) => `  ${JSON.stringify(path)}: ${JSON.stringify(out.get(path))},`)
      .join('\n');
  }
}

/** Generates both files from the parsed OpenAPI document. `source` is named in their headers. */
export function generate(document: unknown, source: string): Generated {
  const root = object(document as Json, 'the document');
  if (typeof root['openapi'] !== 'string' || !root['openapi'].startsWith('3.1')) {
    throw new UnknownConstruct('openapi', 'a version other than 3.1');
  }
  const generator = new Generator(root);
  const header =
    `// Generated from ${source} by scripts/generate-api.ts. Do not edit.\n` +
    '// `pnpm generate` writes it again; a test fails when it differs from the document (spec F13, D-F13-3).\n';
  const routes = generator.routes();
  const writes = generator.writes();
  const types =
    `${header}\n${generator.schemaTypes()}\n` +
    '/** Every route that answers `GET` with a JSON document, and the document it returns. */\n' +
    `export interface Routes {\n${routes.types}\n}\n\n` +
    '/** The query each route takes. A route that is not named here takes none. */\n' +
    `export interface Queries {${routes.queries === '' ? '' : `\n${routes.queries}\n`}}\n\n` +
    '/** Every route that answers `GET`: what it sends, the schema of its document, and the parameters of its path and its query. */\n' +
    `export const routes = {\n${routes.table}\n} as const;\n\n` +
    '/** Every route that answers `POST` but the two that hand out a token: the body it takes (`null`: none) and the document it answers with. */\n' +
    `export interface Writes {${writes.types === '' ? '' : `\n${writes.types}\n`}}\n\n` +
    "/** Every writing route: its body's schema, its answer's schema, the answers that are a document, its idempotency key, and the parameters of its path. */\n" +
    `export const writes = {${writes.table === '' ? '' : `\n${writes.table}\n`}} as const;\n\n` +
    '/** A route the page may write to. */\n' +
    'export type WritingRoute = keyof typeof writes;\n';
  const vocabulary =
    `${header}\n` +
    "/** Every closed vocabulary of the contract: its words, in the server's order, each with the server's sentence. */\n" +
    `export const vocabulary = {\n${generator.vocabulary()}\n} as const;\n\n` +
    "/** Every fact of the machine profile, by its path, with the document's own sentence for it. A list stands as `[]`. */\n" +
    `export const facts: Readonly<Record<string, string>> = {\n${generator.facts()}\n};\n`;
  return { types, vocabulary };
}
