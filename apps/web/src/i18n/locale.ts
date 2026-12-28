// SPDX-License-Identifier: Apache-2.0
// The language the page speaks, and the formatters of that language (spec F13, D-F13-50).
//
// Chosen once, as the page loads and before anything is drawn: the first of the browser's
// languages that a catalogue exists for, else British English. Every part of the page takes its
// sentences from `words` and `common` here, and every number, size and moment is formatted in the
// same language (`shared/format.ts`).

import { enGB } from './en-GB';
import type { Language, Messages } from './messages';

/** Every language the page is written in. A second is one more catalogue and one more row. */
export const LANGUAGES: readonly [Language, ...Language[]] = [{ tag: 'en-GB', dir: 'ltr', messages: enGB }];

/**
 * The first of `preferred` that a catalogue exists for: the same tag, else the same language in
 * another region (`en-US` reads the British catalogue). Else the first catalogue, British English.
 */
export function choose(preferred: readonly string[], among: readonly [Language, ...Language[]] = LANGUAGES): Language {
  const primary = (tag: string): string => tag.toLowerCase().split('-')[0] ?? '';
  for (const wanted of preferred) {
    const exact = among.find((language) => language.tag.toLowerCase() === wanted.toLowerCase());
    if (exact !== undefined) return exact;
    const near = among.find((language) => primary(language.tag) === primary(wanted));
    if (near !== undefined) return near;
  }
  return among[0];
}

/** The languages the browser asks for, in its order; none where there is no browser. */
function asked(): readonly string[] {
  return typeof navigator === 'undefined' ? [] : (navigator.languages ?? [navigator.language]);
}

export const language: Language = choose(asked());
export const messages: Messages = language.messages;
/** What every part of the application says the same way. */
export const common = messages.common;
/** The setup view's own sentences. */
export const words = messages.setup;
/** The frame's and the dashboard's own sentences (spec F14, D-F14-22). */
export const frame = messages.frame;
export const board = messages.dashboard;

/** Marks the document with the language and the direction of its script, so both are read right. */
export function speak(root: HTMLElement): void {
  root.lang = language.tag;
  root.dir = language.dir;
}
