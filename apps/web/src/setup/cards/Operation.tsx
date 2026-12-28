// SPDX-License-Identifier: Apache-2.0
// A long operation the page asked for — a sync, a measurement, a sign-in, an undo — as
// `Status.operation` and the stream's `operation` events say it stands (spec F13, D-F13-35;
// spec F12, D-F12-62). The page shows its end; it does not guess it.

import { Match, Show, Switch, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Refusal } from '../../shared/api/client';
import type { ErrorBody, Operation, OperationKind } from '../../shared/api/fire-v1.gen';
import { Moment, Refused } from '../../shared/ui/pieces';

/** Fire's error document, as a refusal the page draws (D-F13-46). */
export function refusalOf(error: ErrorBody): Refusal {
  return {
    by: 'fire',
    status: 0,
    code: error.code,
    reason: error.reason ?? null,
    message: error.message,
    exitCode: error.exit_code,
    holder: error.holder ?? null,
    holderPid: error.holder_pid ?? null
  };
}

/** The operation of one kind, when it is the one `Status.operation` holds. */
export function operationOf(operation: Operation | null | undefined, kind: OperationKind): Operation | undefined {
  return operation?.kind === kind ? operation : undefined;
}

export function OperationShown(props: { operation: Operation | undefined; children?: JSX.Element }): JSX.Element {
  const w = words.operation;
  return (
    <Show when={props.operation}>
      {(operation) => (
        <div class="operation" data-state={operation().state} role="status">
          <Switch>
            <Match when={operation().state === 'running'}>
              <p>{w.running[operation().kind]}</p>
              {props.children}
            </Match>
            <Match when={operation().state === 'succeeded'}>
              <p>
                {w.succeeded[operation().kind]} <Moment at={operation().finished} />
              </p>
            </Match>
            <Match when={operation().state === 'failed'}>
              <p class="lead">{w.failed[operation().kind]}</p>
              <Show when={operation().error}>{(error) => <Refused refusal={refusalOf(error())} lead={w.failedLead} />}</Show>
            </Match>
          </Switch>
        </div>
      )}
    </Show>
  );
}
