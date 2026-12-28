// SPDX-License-Identifier: Apache-2.0
// Every part says whether this Fire serves it (spec F14, D-F14-5). Where `status.api_features`
// names the part's feature, the part is drawn and reads its document; where it does not, the part
// is one sentence and makes no request; while the status is not known, nothing is said about what
// the server serves.

import { Match, Switch, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import { useBoard } from '../board';

/** The features a part of the dashboard may need, each with its one sentence. */
export type Feature = keyof typeof words.notServed;

/** The part's sentence for a feature this Fire does not name. */
export function NotServed(props: { feature: Feature }): JSX.Element {
  return (
    <p class="notice" data-kind="missing" data-feature={props.feature}>
      {words.notServed[props.feature]}
    </p>
  );
}

/** Draws `children` only where the server names `feature`; its sentence where it does not; nothing before the status is known. */
export function Served(props: { feature: Feature; children: JSX.Element }): JSX.Element {
  const board = useBoard();
  return (
    <Switch>
      <Match when={board.fire.serves(props.feature) === true}>{props.children}</Match>
      <Match when={board.fire.serves(props.feature) === false}>
        <NotServed feature={props.feature} />
      </Match>
    </Switch>
  );
}

/** A key for `createResource` that reads only where the feature is served, again at every reading. */
export function readable(serves: (feature: string) => boolean | undefined, feature: Feature, reading: () => number): number | false {
  return serves(feature) === true ? reading() : false;
}
