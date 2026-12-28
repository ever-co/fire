// SPDX-License-Identifier: Apache-2.0
// What the page's own code may never hold (spec F13, A-F13-2, A-F13-9, A-F13-10, A-F13-12).
//
// These read the sources and the built assets. They are how a rule of the spec stays true after
// the person who wrote it has gone: a knowledge-base identifier, a token, browser storage, an
// address of another host or markup set from a string in the page's code is a failing test.

import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { beforeAll, describe, expect, it } from 'vitest';

import { productionBuild } from './test/build';

const APP = fileURLToPath(new URL('..', import.meta.url));

function filesUnder(folder: string): string[] {
  return readdirSync(folder, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? filesUnder(join(folder, entry.name)) : [join(folder, entry.name)]
  );
}

const relative = (path: string): string => path.slice(APP.length).replaceAll('\\', '/');

/** The page's own code: everything under `src/` that is not a test or a test's helper. */
const sources = filesUnder(join(APP, 'src'))
  .filter((path) => !/\.test\.tsx?$/.test(path) && !relative(path).startsWith('src/test/'))
  .map((path) => ({ path: relative(path), text: readFileSync(path, 'utf8') }));
/** The same, without what is generated from the server's document. */
const written = sources.filter((source) => !source.path.endsWith('.gen.ts'));

function offenders(among: { path: string; text: string }[], pattern: RegExp): string[] {
  return among.flatMap((source) =>
    source.text
      .split('\n')
      .map((line, index) => ({ line, at: `${source.path}:${String(index + 1)}` }))
      .filter(({ line }) => pattern.test(line))
      .map(({ line, at }) => `${at}: ${line.trim()}`)
  );
}

describe("the page's own code", () => {
  it('is there to be read', () => {
    expect(written.length).toBeGreaterThan(15);
    expect(sources.some((source) => source.path === 'src/shared/api/fire-v1.gen.ts')).toBe(true);
  });

  it('names no engine, model, family, brain, recipe or store of the knowledge base', () => {
    // An identifier of the knowledge base is `kind.slug`, written as a string.
    const identifier = /['"`](engine|model|family|brain|recipe|store|prior|fix|artifact)\.[a-z0-9][a-z0-9-]*['"`]/;
    expect(offenders(written, identifier)).toEqual([]);
  });

  it('holds no credential and nowhere to keep one', () => {
    // The generated types carry the server's own sentences as comments, one of which names the
    // header. The page's own code names it in one module, the one that holds the session
    // (D-F13-32, A-F13-21): every other module sends what that one signs.
    expect(offenders(written, /authorization|bearer/i).filter((line) => !line.startsWith('src/shared/api/session.ts:'))).toEqual([]);
    expect(offenders(written, /location\.hash|replaceState/).map((line) => line.split(':')[0])).toEqual(
      expect.arrayContaining(['src/shared/api/session.ts'])
    );
    expect(
      offenders(written, /location\.hash|replaceState/).filter((line) => !line.startsWith('src/shared/api/session.ts:'))
    ).toEqual([]);
    expect(offenders(sources, /localStorage|sessionStorage|indexedDB|document\.cookie|\bcookieStore\b/)).toEqual([]);
    expect(offenders(written, /fire_(adm|lch|ses)_|admin\.token|launch[-_]tokens?|FIRE_STATE_DIR/)).toEqual([]);
  });

  it('reads the stream with fetch, never with the reader that cannot send a header', () => {
    expect(offenders(sources, /EventSource/)).toEqual([]);
  });

  it('sets no markup from a string', () => {
    expect(offenders(sources, /innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function\(/)).toEqual([]);
  });

  it('prints no document back out of a JSON library, and logs nothing', () => {
    // A number is formatted for a person on purpose (`format.ts`), never as it happened to parse.
    // The one JSON the page writes is a command's body, in the client (D-F13-51).
    const stringified = offenders(written, /JSON\.stringify/);
    expect(stringified.map((line) => line.split(':')[0])).toEqual(['src/shared/api/client.ts']);
    expect(offenders(written, /\.toString\(\)|console\./)).toEqual([]);
  });

  it('makes an address in one place only, and requests in two', () => {
    // A route is named where a part asks for its document, and nowhere is one put together by hand.
    // A route is named, typed by the generated tables, where the setup view or a card reads or sends;
    // the session and the stream name their own; the frame names the status it opens an area by
    // (spec F14, D-F14-1), and a dashboard page the documents it draws.
    const naming = offenders(written, /['"`]\/fire\/v1/).map((line) => line.split(':')[0] ?? '');
    expect([...new Set(naming.filter((path) => !path.startsWith('src/setup/') && !path.startsWith('src/dashboard/')))].sort()).toEqual([
      'src/App.tsx',
      'src/shared/api/session.ts',
      'src/shared/api/stream.ts'
    ]);
    expect(naming).toContain('src/setup/SetupView.tsx');
    expect(naming).toContain('src/dashboard/Dashboard.tsx');
    expect(offenders(written, /\/fire\/v1[^'"`]*\$\{|['"`]\s*\+\s*['"`]?\/?(fire|runs)\b/)).toEqual([]);
    const fetching = offenders(written, /\bfetch\)?\(/).map((line) => line.split(':')[0]);
    expect([...new Set(fetching)].sort()).toEqual(['src/shared/api/client.ts', 'src/shared/api/session.ts', 'src/shared/api/stream.ts']);
    expect(offenders(written, /XMLHttpRequest|WebSocket|sendBeacon|window\.open|location\.(href|assign|replace)/)).toEqual([]);
  });

  it('names no address of another host', () => {
    expect(offenders(sources, /https?:\/\//)).toEqual([]);
    const page = readFileSync(join(APP, 'index.html'), 'utf8');
    expect(/https?:\/\/|\/\/[a-z]/i.test(page.replace('<!doctype html>', ''))).toBe(false);
    const styles = readFileSync(join(APP, 'src/shared/styles.css'), 'utf8');
    expect(/url\(|@import|@font-face/.test(styles)).toBe(false);
  });

  it('keeps its sentences out of the markup of the sections', () => {
    // Two or more words between tags, in a section, is a sentence that belongs in `src/i18n/en-GB.ts`.
    const sections = written.filter((source) => source.path.startsWith('src/setup/') && source.path.endsWith('.tsx'));
    expect(sections.length).toBeGreaterThan(8);
    const prose = /^\s*(?:<[a-z0-9]+[^>]*>)?\s*[A-Z][a-z]+ [a-z]+[^<>{}=;()]*(?:<\/[a-z0-9]+>)?\s*$/;
    expect(offenders(sections, prose).filter((line) => !/:\s*(\/\/|\*|\/\*)/.test(line))).toEqual([]);
  });
});

describe('the dependencies', () => {
  const manifest = JSON.parse(readFileSync(join(APP, 'package.json'), 'utf8')) as {
    dependencies: Record<string, string>;
    devDependencies: Record<string, string>;
  };

  it('are one at run time, and the tools the spec lists', () => {
    expect(Object.keys(manifest.dependencies)).toEqual(['solid-js']);
    expect(Object.keys(manifest.devDependencies).sort()).toEqual(
      ['@types/node', 'ajv', 'happy-dom', 'typescript', 'vite', 'vite-plugin-solid', 'vitest'].sort()
    );
  });

  it('are each named in the spec, with a reason', () => {
    const spec = readFileSync(join(APP, '../../specs/F13-setup-view/spec.md'), 'utf8');
    for (const name of [...Object.keys(manifest.dependencies), ...Object.keys(manifest.devDependencies)]) {
      expect(spec, name).toContain(`| \`${name}\` |`);
    }
  });
});

describe('the built page', () => {
  let folder = '';
  let files: { path: string; text: string }[] = [];

  beforeAll(async () => {
    folder = mkdtempSync(join(tmpdir(), 'ever-fire-web-dist-'));
    await productionBuild(APP, folder);
    files = filesUnder(folder).map((path) => ({
      path: path.slice(folder.length + 1).replaceAll('\\', '/'),
      text: readFileSync(path, 'utf8')
    }));
    rmSync(folder, { recursive: true, force: true });
  }, 60_000);

  it('is one page, one script and one stylesheet, from its own origin', () => {
    expect(files.map((file) => file.path.replace(/-[A-Za-z0-9_-]{8}\./, '.')).sort()).toEqual([
      'assets/favicon.svg',
      'assets/index.js',
      'assets/style.css',
      'index.html'
    ]);
    // Nothing but the page itself outside `assets/`, the only other path Fire serves without a
    // token, and no file made into a data: address, which the page's policy refuses (A-F13-22).
    expect(files.map((file) => file.path).filter((path) => !path.startsWith('assets/'))).toEqual(['index.html']);
    for (const file of files) expect(/data:[a-z]+\/[a-z0-9.+-]+[;,]/i.test(file.text), file.path).toBe(false);
    const page = files.find((file) => file.path === 'index.html')?.text ?? '';
    expect(page.match(/<script[^>]*>/g)).toEqual([expect.stringMatching(/^<script type="module" crossorigin src="\/assets\/index-[^"]+\.js">$/)]);
    expect(page.match(/<link[^>]*rel="stylesheet"[^>]*>/g)).toEqual([
      expect.stringMatching(/^<link rel="stylesheet" crossorigin href="\/assets\/style-[^"]+\.css">$/)
    ]);
    expect(/<style|\bstyle="|\bon[a-z]+="/.test(page)).toBe(false);
  });

  it('carries a content-security policy that allows its own origin and nothing else', () => {
    const page = files.find((file) => file.path === 'index.html')?.text ?? '';
    const policy = /<meta http-equiv="Content-Security-Policy" content="([^"]+)">/.exec(page)?.[1]?.replaceAll('&#39;', "'");
    expect(policy).toBe(
      "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'"
    );
  });

  it('does not contain the forwarder, a token, or the name of the token file', () => {
    const code = files.filter((file) => file.path !== 'assets/favicon.svg');
    expect(offenders(code, /admin\.token|launch-tokens|fire_(adm|lch|ses)_|FIRE_STATE_DIR|FIRE_WEB_/)).toEqual([]);
    expect(offenders(code, /createForwarder|node:http|UPSTREAM_ADDRESS/)).toEqual([]);
    // The header is named where the session module names it, and nowhere else: to present the
    // launch token and to sign a request with the session (D-F13-32), which a build may join.
    const named = code.flatMap((file) => file.text.match(/authorization/gi) ?? []);
    expect(named.length).toBeGreaterThan(0);
    expect(named.length).toBeLessThanOrEqual(2);
    expect(new Set(named)).toEqual(new Set(['authorization']));
    expect(offenders(code, /localStorage|sessionStorage|document\.cookie|EventSource/)).toEqual([]);
  });

  it('names no address of another host', () => {
    const code = files.filter((file) => file.path !== 'assets/favicon.svg');
    // Solid's own code names the namespaces of SVG, MathML and XLink, which are names and not addresses to fetch.
    const namespaces = /http:\/\/www\.w3\.org\/(2000\/svg|1998\/Math\/MathML|1999\/xlink|1999\/xhtml|XML\/1998\/namespace|2000\/xmlns\/)/g;
    for (const file of code) {
      expect(file.text.replace(namespaces, '').match(/https?:\/\/[^\s"'`)]*/g) ?? [], file.path).toEqual([]);
    }
  });
});
