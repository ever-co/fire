// SPDX-License-Identifier: Apache-2.0
// Where a command a person sent stands (spec F13, D-F13-33, D-F13-46): on its way, asked — which
// is all a `202` says — or not taken, in the words of whoever refused it, with its codes.

import { Match, Switch, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import { Refused, Unexpected, Unreachable } from '../../shared/ui/pieces';
import type { Sent } from '../fire';

/** A command that was not taken: refused, not answered, or not sent. */
export function NotTaken(props: { outcome: Exclude<Outcome<unknown>, { kind: 'document' }> }): JSX.Element {
  return (
    <Switch>
      <Match when={props.outcome.kind === 'refused' && props.outcome}>{(refused) => <Refused refusal={refused().refusal} />}</Match>
      <Match when={props.outcome.kind === 'unreachable' && props.outcome}>
        {(unreachable) => <Unreachable saidBy={unreachable().saidBy} message={unreachable().message} reason={unreachable().reason} />}
      </Match>
      <Match when={props.outcome.kind === 'unexpected' && props.outcome}>{(unexpected) => <Unexpected status={unexpected().status} />}</Match>
    </Switch>
  );
}

/**
 * Where a command stands. `asked` is what is said of a command Fire took; `null` once the documents
 * say what came of it, so that words about something under way do not outlive it (D-F13-82).
 */
export function SentShown<T>(props: { state: Sent<T>; asked?: string | null }): JSX.Element {
  return (
    <div class="sent" role="status">
      <Switch>
        <Match when={props.state.kind === 'sending'}>
          <p class="quiet">{words.commands.sending}</p>
        </Match>
        <Match when={props.state.kind === 'asked' && props.asked !== null}>
          <p>{props.asked ?? words.commands.asked}</p>
        </Match>
        <Match when={props.state.kind === 'failed' && props.state}>{(failed) => <NotTaken outcome={failed().outcome} />}</Match>
      </Switch>
    </div>
  );
}
