// SPDX-License-Identifier: Apache-2.0
// Drawing a part of the page into a document, and reading it back as a person would (for tests).

import type { JSX } from 'solid-js';
import { render } from 'solid-js/web';
import { afterEach } from 'vitest';

const disposers: (() => void)[] = [];
afterEach(() => {
  for (const dispose of disposers.splice(0)) dispose();
  document.body.replaceChildren();
});

export function draw(view: () => JSX.Element): HTMLElement {
  const root = document.createElement('div');
  document.body.append(root);
  disposers.push(render(view, root));
  return root;
}

/** Elements a browser starts on a line of their own: reading across one puts a space there. */
const BLOCKS = new Set(
  'DT DD P LI H1 H2 H3 H4 H5 H6 DIV SUMMARY DETAILS SECTION UL OL DL LEGEND LABEL BUTTON PRE FIELDSET OPTION SELECT HEADER NAV MAIN FOOTER'.split(' ')
);

/** The text a person reads, in reading order, with runs of white space as one space. */
export function read(element: Element | null | undefined): string {
  const parts: string[] = [];
  const walk = (node: Node): void => {
    if (node.nodeType === Node.TEXT_NODE) parts.push(node.textContent ?? '');
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const block = BLOCKS.has((node as Element).tagName);
    if (block) parts.push(' ');
    node.childNodes.forEach(walk);
    if (block) parts.push(' ');
  };
  if (element !== null && element !== undefined) walk(element);
  return parts.join('').replace(/\s+/g, ' ').trim();
}

export const all = (root: ParentNode, selector: string): Element[] => [...root.querySelectorAll(selector)];
