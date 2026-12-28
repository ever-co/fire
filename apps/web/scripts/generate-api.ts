// SPDX-License-Identifier: Apache-2.0
// Writes `src/shared/api/fire-v1.gen.ts` and `vocabulary.gen.ts` from the server's OpenAPI
// document (spec F13, D-F13-3). Run it with `pnpm generate` after the document changes.

import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { generate } from './openapi-to-ts.ts';

/** The document, as the repository keeps it. The path is what the generated headers name. */
export const SOURCE = 'crates/fire-server/openapi/fire-v1.json';

const at = (path: string): string => fileURLToPath(new URL(path, import.meta.url));

const document: unknown = JSON.parse(readFileSync(at(`../../../${SOURCE}`), 'utf8'));
const generated = generate(document, SOURCE);
writeFileSync(at('../src/shared/api/fire-v1.gen.ts'), generated.types);
writeFileSync(at('../src/shared/api/vocabulary.gen.ts'), generated.vocabulary);
process.stdout.write('wrote src/shared/api/fire-v1.gen.ts and src/shared/api/vocabulary.gen.ts\n');
