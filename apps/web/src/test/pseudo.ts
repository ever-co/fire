// SPDX-License-Identifier: Apache-2.0
// The pseudo-language of the tests (spec F13, D-F13-50): British English with every letter
// accented and every sentence about forty per cent longer, between marks. A sentence of the page's
// own that is not taken from the catalogue shows up unaccented; a layout that holds only English
// shows up too long.
//
// What is between backticks is a command and stays as it is, as the page draws it as code.

const PLAIN = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ';
const ACCENTED = 'áƀçđéƒĝĥíĵķĺɱñóþǫŕšţúṽŵẋýžÁƁÇĐÉƑĜĤÍĴĶĹṀÑÓÞǪŔŠŢÚṼŴẊÝŽ';

const MAP = new Map([...PLAIN].map((letter, at) => [letter, [...ACCENTED][at] ?? letter]));

/** The marks around a sentence of the pseudo-language. */
export const OPEN = '⟦';
export const CLOSE = '⟧';

function accent(text: string): string {
  return text
    .split('`')
    .map((part, at) => (at % 2 === 1 ? part : [...part].map((letter) => MAP.get(letter) ?? letter).join('')))
    .join('`');
}

/** One sentence in the pseudo-language. */
export function pseudoText(text: string): string {
  if (text.trim() === '') return text;
  const longer = '·'.repeat(Math.ceil(text.length * 0.4));
  return `${OPEN}${accent(text)} ${longer}${CLOSE}`;
}

/** A catalogue in the pseudo-language: the same shape, every sentence and every sentence a message returns. */
export function pseudo<T>(catalogue: T): T {
  const walk = (value: unknown): unknown => {
    if (typeof value === 'string') return pseudoText(value);
    if (typeof value === 'function') {
      return (...parameters: unknown[]) => walk((value as (...p: unknown[]) => unknown)(...parameters));
    }
    // A message with parts: its words are accented, the parts the page passes in are left alone.
    if (Array.isArray(value)) return value.map((part) => (typeof part === 'string' ? pseudoText(part) : part));
    if (value !== null && typeof value === 'object') {
      return Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, walk(inner)]));
    }
    return value;
  };
  return walk(catalogue) as T;
}

/** Whether a piece of text is written in no language: figures, signs and space only. */
export function wordless(text: string): boolean {
  return !/[A-Za-z]/.test(text);
}
