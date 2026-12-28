// SPDX-License-Identifier: Apache-2.0
// The page inside `fire` (spec F13, D-F13-31; spec F12, D-F12-53, A-F12-31).
//
// `pnpm --filter ever-fire-web build` writes `dist/`. `pnpm --filter ever-fire-web embed` copies it
// to `crates/fire-server/web/` with a `manifest.json` that lists each file's path, media type, size
// and SHA-256, sorted by path; `fire-server`'s build script reads that folder and nothing else, so
// a Rust build needs no Node. The copy is checked in, like the OpenAPI document, and
// `embed --check` (run by the view's tests too) fails when it is not what a fresh build gives.
//
// The server serves `/` and `/assets/<name>` without a token and nothing else (F12 D-F12-53), so a
// build that holds any other file — or a name the server's path check would not take, or a kind of
// file this list has no media type for — is refused here, before it can reach the binary.

import { createHash } from 'node:crypto';
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

/** The media type of each kind of file the page is built of. Another kind stops the copy. */
export const MEDIA_TYPES: Readonly<Record<string, string>> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml'
};

/** One file of the page, as the server serves it. */
export interface ManifestFile {
  /** `index.html`, or `assets/<name>`. */
  path: string;
  media_type: string;
  /** Its size in bytes. */
  bytes: number;
  /** The SHA-256 of its bytes, in lower-case hexadecimal. */
  sha256: string;
}

export interface Manifest {
  files: ManifestFile[];
}

/** Thrown when a build holds what the server would not serve. */
export class EmbedRefused extends Error {
  constructor(what: string) {
    super(`${what}. The server serves index.html and assets/<name> only (spec F12, D-F12-53).`);
    this.name = 'EmbedRefused';
  }
}

/** The files the folder that is copied may hold besides the page: the manifest and the line that keeps Git off the bytes. */
const KEPT = new Set(['manifest.json', '.gitattributes']);
/** A name the server's path check takes: one segment, of letters, digits, `.`, `_` and `-`. */
const NAME = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

/** Every file under a folder, by its path inside it with `/` between segments, with its bytes. */
export function filesUnder(folder: string, inside = ''): { path: string; bytes: Uint8Array }[] {
  return readdirSync(join(folder, inside), { withFileTypes: true })
    .flatMap((entry) => {
      const path = inside === '' ? entry.name : `${inside}/${entry.name}`;
      return entry.isDirectory() ? filesUnder(folder, path) : [{ path, bytes: new Uint8Array(readFileSync(join(folder, path))) }];
    })
    .sort((one, other) => (one.path < other.path ? -1 : one.path > other.path ? 1 : 0));
}

/** The manifest of a build, refusing any file the server would not serve. */
export function manifestOf(files: readonly { path: string; bytes: Uint8Array }[]): Manifest {
  const listed: ManifestFile[] = [];
  for (const file of files) {
    const name = file.path.startsWith('assets/') ? file.path.slice('assets/'.length) : file.path;
    if (file.path !== 'index.html' && (!file.path.startsWith('assets/') || !NAME.test(name))) {
      throw new EmbedRefused(`the build holds ${JSON.stringify(file.path)}`);
    }
    const extension = /\.[a-z0-9]+$/.exec(name)?.[0] ?? '';
    const media = MEDIA_TYPES[extension];
    if (media === undefined) throw new EmbedRefused(`the build holds ${JSON.stringify(file.path)}, a kind of file with no media type here`);
    listed.push({ path: file.path, media_type: media, bytes: file.bytes.length, sha256: createHash('sha256').update(file.bytes).digest('hex') });
  }
  if (!listed.some((file) => file.path === 'index.html')) throw new EmbedRefused('the build holds no index.html');
  listed.sort((one, other) => (one.path < other.path ? -1 : one.path > other.path ? 1 : 0));
  return { files: listed };
}

/** The manifest as the file holds it: two spaces, one file per entry, a line feed at the end. */
export function manifestText(manifest: Manifest): string {
  return `${JSON.stringify(manifest, null, 2)}\n`;
}

/** Copies a build to the folder `fire-server` embeds, replacing what was there. Returns the manifest. */
export function embed(dist: string, target: string): Manifest {
  const files = filesUnder(dist);
  const manifest = manifestOf(files);
  mkdirSync(target, { recursive: true });
  for (const entry of readdirSync(target)) {
    if (!KEPT.has(entry)) rmSync(join(target, entry), { recursive: true, force: true });
  }
  for (const file of files) {
    mkdirSync(join(target, file.path, '..'), { recursive: true });
    writeFileSync(join(target, file.path), file.bytes);
  }
  writeFileSync(join(target, 'manifest.json'), manifestText(manifest));
  return manifest;
}

/** What differs between a build and the copy that is checked in: one line for each difference, none when they agree. */
export function check(dist: string, target: string): string[] {
  const manifest = manifestOf(filesUnder(dist));
  let copied: { path: string; bytes: Uint8Array }[];
  try {
    copied = filesUnder(target);
  } catch {
    return [`there is no copy at ${target}: run pnpm --filter ever-fire-web embed`];
  }
  const differences: string[] = [];
  const written = copied.find((file) => file.path === 'manifest.json');
  if (written === undefined || new TextDecoder().decode(written.bytes) !== manifestText(manifest)) {
    differences.push('manifest.json is not the manifest of this build');
  }
  const byPath = new Map(copied.filter((file) => !KEPT.has(file.path)).map((file) => [file.path, file.bytes]));
  const built = new Map(filesUnder(dist).map((file) => [file.path, file.bytes]));
  for (const [path, bytes] of built) {
    const there = byPath.get(path);
    if (there === undefined) differences.push(`${path} is built and not copied`);
    else if (Buffer.compare(Buffer.from(there), Buffer.from(bytes)) !== 0) differences.push(`${path} differs from the build`);
  }
  for (const path of byPath.keys()) if (!built.has(path)) differences.push(`${path} is copied and not built`);
  return differences;
}

const APP = fileURLToPath(new URL('..', import.meta.url));
/** Where the build is, and where the copy `fire-server` embeds is kept. */
export const DIST = join(APP, 'dist');
export const TARGET = join(APP, '../../crates/fire-server/web');

if (import.meta.main) {
  if (process.argv.includes('--check')) {
    const differences = check(DIST, TARGET);
    if (differences.length > 0) {
      process.stderr.write(
        `The page fire embeds is not this build (spec F12, A-F12-31):\n${differences.map((line) => `  ${line}`).join('\n')}\n` +
          'Run pnpm --filter ever-fire-web build and pnpm --filter ever-fire-web embed, and commit crates/fire-server/web/.\n'
      );
      process.exitCode = 1;
    } else {
      process.stdout.write('crates/fire-server/web/ is this build\n');
    }
  } else {
    const manifest = embed(DIST, TARGET);
    process.stdout.write(`copied ${String(manifest.files.length)} files to crates/fire-server/web/\n`);
  }
}
