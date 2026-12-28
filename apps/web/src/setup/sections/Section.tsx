// SPDX-License-Identifier: Apache-2.0
// One part of the page: a landmark with its heading (spec F13, D-F13-14).
//
// Headings follow the page's outline: a part is one level below what it is drawn in — the page's
// title, or the heading of the step it is a card of (D-F13-34) — and its groups one level below
// it. So a card reused in a step keeps its headings in order (D-F13-49).

import { createContext, useContext, type JSX } from 'solid-js';
import { Dynamic } from 'solid-js/web';

import { Prose } from '../../shared/ui/pieces';

/** The level of the heading a part drawn here takes. The page's title is 1. */
const Level = createContext(2);

/** Draws its children one heading level further in: inside a step whose heading is at `level`. */
export function Inside(props: { level: number; children: JSX.Element }): JSX.Element {
  return <Level.Provider value={props.level + 1}>{props.children}</Level.Provider>;
}

const tag = (level: number): string => `h${String(Math.min(level, 6))}`;

export function Section(props: { id: string; heading: string; intro?: string; children: JSX.Element }): JSX.Element {
  const level = useContext(Level);
  return (
    <section id={props.id} aria-labelledby={`${props.id}-heading`}>
      <Dynamic component={tag(level)} id={`${props.id}-heading`} tabindex="-1">
        {props.heading}
      </Dynamic>
      {props.intro === undefined ? null : (
        <p class="intro">
          <Prose text={props.intro} />
        </p>
      )}
      <Level.Provider value={level + 1}>{props.children}</Level.Provider>
    </section>
  );
}

/**
 * A named group inside a part, a level below the part's heading, or — `level={4}` — two levels
 * below, inside another group. The levels are the part's, wherever the part is drawn.
 */
export function Group(props: { heading: string; level?: 3 | 4; children: JSX.Element }): JSX.Element {
  const level = useContext(Level);
  return (
    <div class="group">
      <Dynamic component={tag(level + (props.level === 4 ? 1 : 0))}>{props.heading}</Dynamic>
      {props.children}
    </div>
  );
}

/**
 * A heading inside a part: at the level of the part's groups (`under` 0), or one or two levels
 * below them, wherever the part is drawn.
 */
export function Heading(props: { under?: 0 | 1 | 2; id?: string; children: JSX.Element }): JSX.Element {
  const level = useContext(Level);
  return (
    <Dynamic component={tag(level + (props.under ?? 0))} id={props.id}>
      {props.children}
    </Dynamic>
  );
}

/** The level a heading drawn here takes, for a part that draws its own. */
export function useLevel(): number {
  return useContext(Level);
}
