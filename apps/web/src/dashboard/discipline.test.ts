// SPDX-License-Identifier: Apache-2.0
// What the dashboard's own code may never hold (spec F14, D-F14-3, D-F14-4, D-F14-6, A-F14-3,
// A-F14-4): an order of its own, a figure worked out from figures, a number to compare with, a
// knowledge-base identifier, a credential or a place to keep one, a stream read another way, markup
// from a string, an address of its own, a sentence outside the catalogue, or a second drawing of
// what the setup view already draws.

import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

const HERE = fileURLToPath(new URL('.', import.meta.url));

function filesUnder(folder: string): string[] {
  return readdirSync(folder, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? filesUnder(join(folder, entry.name)) : [join(folder, entry.name)]
  );
}

/** The dashboard's own code: every module under `src/dashboard` that is not a test. */
const sources = filesUnder(HERE)
  .filter((path) => /\.tsx?$/.test(path) && !/\.test\.tsx?$/.test(path))
  .map((path) => ({ path: path.slice(HERE.length).replaceAll('\\', '/'), text: readFileSync(path, 'utf8') }));

/** The code with its comments and the text of its strings taken out, so a rule reads only code. */
function codeOf(text: string): string {
  return text
    .replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, ' '))
    .replace(/\/\/[^\n]*/g, '')
    .replace(/'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"|`(?:\\.|[^`\\])*`/g, (literal) => literal.replace(/[^\n]/g, ' '));
}

function offenders(among: { path: string; text: string }[], pattern: RegExp, read: (text: string) => string = codeOf): string[] {
  return among.flatMap((source) =>
    read(source.text)
      .split('\n')
      .map((line, index) => ({ line, at: `${source.path}:${String(index + 1)}` }))
      .filter(({ line }) => pattern.test(line))
      .map(({ line, at }) => `${at}: ${line.trim()}`)
  );
}

describe("the dashboard's own code", () => {
  it('is there to be read', () => {
    expect(sources.map((source) => source.path)).toEqual(expect.arrayContaining(['Dashboard.tsx', 'area.ts', 'pages/Overview.tsx', 'parts/Offers.tsx']));
  });

  it('orders nothing and works out no figure (D-F14-6)', () => {
    expect(offenders(sources, /\.(sort|toSorted|reverse|toReversed|reduce|reduceRight)\(/)).toEqual([]);
  });

  it('holds no number outside its parts, and no arithmetic of its own anywhere (D-F14-6)', () => {
    expect(offenders(sources, /\bMath\./)).toEqual([]);
    const outside = sources.filter((source) => !source.path.startsWith('parts/'));
    // A number literal other than nought and one, in code: a threshold, a count or a limit.
    expect(offenders(outside, /(?<![\w$.])(?:\d*\.\d+|[2-9]\d*|1\d+|0\d+)(?![\w$])/)).toEqual([]);
  });

  it('names no engine, model, family, brain, recipe or store of the knowledge base', () => {
    const identifier = /['"`](engine|model|family|brain|recipe|store|prior|fix|artifact)\.[a-z0-9][a-z0-9-]*['"`]/;
    expect(offenders(sources, identifier, (text) => text)).toEqual([]);
  });

  it('holds no credential, keeps nothing, reads the stream one way and sets no markup from a string', () => {
    const raw = (text: string): string => text;
    expect(offenders(sources, /authorization|bearer/i, raw)).toEqual([]);
    expect(offenders(sources, /localStorage|sessionStorage|indexedDB|document\.cookie|\bcookieStore\b|caches\./, raw)).toEqual([]);
    expect(offenders(sources, /EventSource/, raw)).toEqual([]);
    expect(offenders(sources, /innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function\(/, raw)).toEqual([]);
  });

  it('writes no address: neither the location nor the history (D-F14-2)', () => {
    expect(offenders(sources, /\blocation\b|\bhistory\.|pushState|replaceState|window\.open/)).toEqual([]);
  });

  it('keeps its sentences in the catalogue', () => {
    // Two or more words between tags is a sentence that belongs in `src/i18n/en-GB.ts`.
    const prose = /^\s*(?:<[a-z0-9]+[^>]*>)?\s*[A-Z][a-z]+ [a-z]+[^<>{}=;()]*(?:<\/[a-z0-9]+>)?\s*$/;
    const markup = sources.filter((source) => source.path.endsWith('.tsx'));
    expect(offenders(markup, prose, (text) => text).filter((line) => !/:\s*(\/\/|\*|\/\*)/.test(line))).toEqual([]);
  });

  it("draws no review, plan, candidate, brain card or endpoint card of its own: the setup view's components draw them (D-F14-4)", () => {
    const defines = /\bfunction\s+(Review|Plan|Candidate|Brain|Ready|Endpoint|Undo|Measured|Judged|Catalogue|Knowledge)\w*\s*\(/;
    expect(offenders(sources, defines)).toEqual([]);
  });
});
