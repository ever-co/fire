// SPDX-License-Identifier: Apache-2.0
// The page inside `fire` (spec F13, D-F13-31; spec F12, D-F12-53, A-F12-31; the last sentence of
// A-F13-22): what the copy holds, what it refuses, and that the copy checked in is this build.

import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterEach, beforeAll, describe, expect, it } from 'vitest';

import { productionBuild } from '../src/test/build.ts';
import { check, embed, EmbedRefused, filesUnder, manifestOf, manifestText, TARGET } from './embed.ts';

const APP = fileURLToPath(new URL('..', import.meta.url));
const bytes = (text: string): Uint8Array => new TextEncoder().encode(text);

const made: string[] = [];
afterEach(() => {
  for (const folder of made.splice(0)) rmSync(folder, { recursive: true, force: true });
});
function folder(): string {
  const one = mkdtempSync(join(tmpdir(), 'ever-fire-web-embed-'));
  made.push(one);
  return one;
}
function write(root: string, files: Record<string, string>): void {
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(join(root, path, '..'), { recursive: true });
    writeFileSync(join(root, path), text);
  }
}

const PAGE = { 'index.html': '<!doctype html>', 'assets/index-AbCd1234.js': 'run()', 'assets/style-AbCd1234.css': 'p{}', 'assets/favicon.svg': '<svg/>' };

describe('the manifest', () => {
  it("lists each file's path, media type, size and SHA-256, sorted by path", () => {
    const manifest = manifestOf(Object.entries(PAGE).map(([path, text]) => ({ path, bytes: bytes(text) })));
    expect(manifest.files.map((file) => file.path)).toEqual(['assets/favicon.svg', 'assets/index-AbCd1234.js', 'assets/style-AbCd1234.css', 'index.html']);
    expect(manifest.files[3]).toEqual({
      path: 'index.html',
      media_type: 'text/html; charset=utf-8',
      bytes: 15,
      sha256: createHash('sha256').update('<!doctype html>').digest('hex')
    });
    expect(manifest.files.map((file) => file.media_type)).toEqual(['image/svg+xml', 'text/javascript; charset=utf-8', 'text/css; charset=utf-8', 'text/html; charset=utf-8']);
    // The digest of an empty file is the one every tool prints for nothing.
    expect(manifestOf([{ path: 'index.html', bytes: bytes('') }]).files[0]?.sha256).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
    expect(manifestText(manifest).endsWith('}\n')).toBe(true);
  });

  it.each([
    ['a file beside the page', 'favicon.svg'],
    ['a folder inside the assets', 'assets/fonts/a.css'],
    ['a name the server would not take', 'assets/.hidden.js'],
    ['a kind of file with no media type', 'assets/picture.png'],
    ['a second page', 'about.html']
  ])('refuses %s', (_name, path) => {
    expect(() => manifestOf([{ path: 'index.html', bytes: bytes('x') }, { path, bytes: bytes('x') }])).toThrow(EmbedRefused);
  });

  it('refuses a build with no index.html', () => {
    expect(() => manifestOf([{ path: 'assets/a.js', bytes: bytes('x') }])).toThrow(/no index\.html/);
  });
});

describe('the copy', () => {
  it('is the build and its manifest, and the check finds every way it can drift', () => {
    const dist = folder();
    const target = folder();
    write(dist, PAGE);
    write(target, { '.gitattributes': '* -text\n', 'assets/old-11111111.js': 'old' });
    embed(dist, target);
    // The old build's file is gone, the line that keeps Git off the bytes is kept.
    expect(filesUnder(target).map((file) => file.path)).toEqual([
      '.gitattributes',
      'assets/favicon.svg',
      'assets/index-AbCd1234.js',
      'assets/style-AbCd1234.css',
      'index.html',
      'manifest.json'
    ]);
    expect(check(dist, target)).toEqual([]);

    write(dist, { 'assets/index-AbCd1234.js': 'run(); run()' });
    expect(check(dist, target)).toEqual(['manifest.json is not the manifest of this build', 'assets/index-AbCd1234.js differs from the build']);
    embed(dist, target);
    write(target, { 'assets/extra-22222222.js': 'x' });
    expect(check(dist, target)).toEqual(['assets/extra-22222222.js is copied and not built']);
    rmSync(join(target, 'assets/extra-22222222.js'));
    rmSync(join(target, 'index.html'));
    expect(check(dist, target)).toEqual(['index.html is built and not copied']);
  });
});

describe('the page fire embeds', () => {
  let dist = '';
  beforeAll(async () => {
    dist = mkdtempSync(join(tmpdir(), 'ever-fire-web-dist-'));
    await productionBuild(APP, dist);
  }, 60_000);

  it('is this build, byte for byte (A-F12-31): `pnpm --filter ever-fire-web embed` makes it again', () => {
    const differences = check(dist, TARGET);
    rmSync(dist, { recursive: true, force: true });
    expect(differences).toEqual([]);
    const manifest = JSON.parse(readFileSync(join(TARGET, 'manifest.json'), 'utf8')) as { files: { path: string }[] };
    // Every file but the page itself is under `assets/` (D-F13-31), the icon included.
    expect(manifest.files.map((file) => file.path).filter((path) => !path.startsWith('assets/'))).toEqual(['index.html']);
    expect(manifest.files.map((file) => file.path)).toContain('assets/favicon.svg');
  });
});
