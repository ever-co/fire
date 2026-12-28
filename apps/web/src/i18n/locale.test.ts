// SPDX-License-Identifier: Apache-2.0
// The catalogues and the choice of language (spec F13, D-F13-50, A-F13-30).
//
// What the compiler refuses is tested by `@ts-expect-error`: the view's gate runs the compiler
// over the tests, and a line that stopped being an error fails it.

import { describe, expect, it } from 'vitest';

import { count, figure, list, size } from '../shared/format';
import { enGB } from './en-GB';
import { choose, language, LANGUAGES } from './locale';
import type { Language, Messages } from './messages';

describe('a catalogue', () => {
  it('of another language holds every message with its parameters, or it does not compile', () => {
    const { lede: _missing, ...withoutLede } = enGB.setup;
    // @ts-expect-error -- `setup.lede` is missing: a catalogue that misses a message is refused.
    const incomplete: Messages = { ...enGB, setup: withoutLede };
    const otherParameters: Messages = {
      ...enGB,
      // @ts-expect-error -- a message that takes other parameters than the English one is refused.
      setup: { ...enGB.setup, catalogue: { ...enGB.setup.catalogue, count: ({ total }: { total: string }) => total } }
    };
    // The words themselves are free: that is what another language changes.
    const otherWords: Messages = { ...enGB, setup: { ...enGB.setup, title: 'Ce que Fire a trouvé' } };
    expect([incomplete, otherParameters, otherWords].every((catalogue) => typeof catalogue === 'object')).toBe(true);
  });

  it('says a count as the language counts it', () => {
    expect(size(1)).toBe('1 byte');
    expect(size(2)).toBe('2 bytes');
    expect(size(0)).toBe('0 bytes');
  });
});

describe('the language', () => {
  const english = LANGUAGES[0];
  const welsh: Language = { tag: 'cy-GB', dir: 'ltr', messages: enGB };
  const arabic: Language = { tag: 'ar', dir: 'rtl', messages: enGB };

  it('is the first the browser asks for that a catalogue exists for, else British English', () => {
    expect(choose([])).toBe(english);
    expect(choose(['fr-FR', 'de'])).toBe(english);
    expect(choose(['en-US'])).toBe(english);
    expect(choose(['EN-gb'])).toBe(english);
    expect(choose(['fr', 'cy', 'en-GB'], [english, welsh])).toBe(welsh);
    expect(choose(['ar-EG'], [english, arabic]).dir).toBe('rtl');
  });

  it('is British English on this page, and numbers and lists are formatted in it', () => {
    expect(language.tag).toBe('en-GB');
    expect(count(1_234_567)).toBe('1,234,567');
    expect(figure(1.25)).toBe('1.3');
    expect(list(['one', 'two', 'three'])).toBe('one, two and three');
  });
});
