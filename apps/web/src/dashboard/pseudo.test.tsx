// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The dashboard in the pseudo-language (spec F14, D-F14-22, A-F14-16; F13 D-F13-50): every sentence
// of the page's own comes from the catalogue, so a sentence written into a page shows up with plain
// letters. What is not the page's — a server's word, an identifier, a moment, a number — is marked
// as such in the markup and let through.

import { describe, expect, it, vi } from 'vitest';

import { board as words } from '../i18n/locale';
import { all, draw } from '../test/dom';
import { OPEN, wordless } from '../test/pseudo';
import { replay } from '../test/recordings';
import { settled } from '../test/wait';
import { PAGES } from './board';
import { Dashboard } from './Dashboard';

vi.mock('../i18n/en-GB', async (original) => {
  const english = await original<typeof import('../i18n/en-GB')>();
  const { pseudo: toPseudo } = await import('../test/pseudo');
  return { ...english, enGB: toPseudo(english.enGB) };
});

const NOT_THE_PAGES = 'code, kbd, samp, pre, time, data, [translate="no"], [lang]';
const ATTRIBUTES = ['aria-label', 'title', 'alt', 'placeholder', 'aria-description'];

/** Every piece of text on the page that is in no catalogue, with where it is. */
function unaccented(root: HTMLElement): string[] {
  const found: string[] = [];
  const walker = root.ownerDocument.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const parent = node.parentElement;
    const text = node.textContent ?? '';
    if (parent === null || wordless(text) || parent.closest(NOT_THE_PAGES) !== null) continue;
    found.push(`${parent.tagName.toLowerCase()}: ${text.trim()}`);
  }
  for (const element of root.querySelectorAll('*')) {
    if (element.closest(NOT_THE_PAGES) !== null) continue;
    for (const name of ATTRIBUTES) {
      const value = element.getAttribute(name);
      if (value !== null && !wordless(value)) found.push(`[${name}]: ${value}`);
    }
  }
  return found;
}

describe('the dashboard in the pseudo-language', () => {
  it('draws every page with sentences from the catalogue only', async () => {
    const root = draw(() => <Dashboard fetch={replay('setup-rerun')} onSetup={() => undefined} />);
    await settled(() => expect(root.textContent).toContain(OPEN));
    for (const page of PAGES) {
      const button = all(root, 'nav button').find((one) => one.textContent === words.pages[page]) as HTMLButtonElement;
      button.click();
      await settled(() => expect(document.activeElement?.id).toBe('page-heading'));
      // Every part has its answer: none still says it is reading.
      await settled(() => expect(root.querySelector('main')?.textContent).not.toContain('…'));
      expect(unaccented(root), page).toEqual([]);
    }
  });
});
