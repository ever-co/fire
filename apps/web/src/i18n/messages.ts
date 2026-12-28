// SPDX-License-Identifier: Apache-2.0
// The shape of a catalogue of the page's own sentences (spec F13, D-F13-50, D-F13-61).
//
// It is the English catalogue's shape with every sentence widened to a string, so English is
// where a message is added, and a catalogue of another language is checked by the compiler to
// hold every message, each with the same parameters. A message that takes values takes one
// object of named parameters, so a language may put them in any order.

import type { JSX } from 'solid-js';

import type { enGB } from './en-GB';

/**
 * A sentence with parts drawn by the page inside it — a word of the contract, an identifier, a
 * size — in the order the language puts them. Its words are strings; the parts are passed in.
 */
export type Rich = JSX.Element[];

/** A catalogue's shape from the English one: the words are free, the structure and the parameters are not. */
export type Widen<T> = T extends string
  ? string
  : T extends (...parameters: infer P) => infer R
    ? (...parameters: P) => R extends string ? string : R
    : T extends object
      ? { readonly [K in keyof T]: Widen<T[K]> }
      : T;

export type Messages = Widen<typeof enGB>;

/** A language a catalogue is written in: its tag, and the direction its script is written in. */
export interface Language {
  tag: string;
  dir: 'ltr' | 'rtl';
  messages: Messages;
}
