// SPDX-License-Identifier: Apache-2.0
// Undo (spec F13, D-F13-44): every run `GET /fire/v1/undo` lists, newest first, with how much it
// holds open and kept; "Undo" on exactly the runs whose `may_undo` is true — the order runs may be
// undone in is the server's — behind a confirmation that says what is removed and what is kept,
// the model files kept unless the person ticks to remove them. The `undo` operation's report is
// drawn as `fire undo` prints it: what was undone, what was kept and in which files, and what was
// left — with the reason, `UNDO_IRREVERSIBLE` among them (D-F15-40) — or could not be undone.

import { createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Operation, UndoReport } from '../../shared/api/fire-v1.gen';
import { count } from '../../shared/format';
import { Id, Shown, Size } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { Group } from '../sections/Section';
import { OperationShown, operationOf } from './Operation';
import { SentShown } from './Sent';
import { Confirm } from './SettingUp';

/** The report of an undo, as `fire undo` prints it. */
export function UndoReportShown(props: { report: UndoReport }): JSX.Element {
  const w = words.undoCard;
  return (
    <For each={props.report.runs}>
      {(run) => (
        <div class="undo-report">
          <p class="lead">
            {w.reportFor} <Id>{run.run_id}</Id>
          </p>
          <ul class="plain">
            <li>{w.undone({ n: count(run.undone.length) })}</li>
            <Show when={run.already_undone.length > 0}>
              <li>{w.alreadyUndone({ n: count(run.already_undone.length) })}</li>
            </Show>
            <For each={run.kept}>
              {(kept) => (
                <li>
                  {w.keptRecord({ record: count(kept.undo_ref) })}{' '}
                  <For each={kept.files}>
                    {(file) => (
                      <>
                        <Id>{file}</Id>{' '}
                      </>
                    )}
                  </For>
                </li>
              )}
            </For>
            <For each={run.left}>
              {(left) => (
                <li>
                  {w.left({ record: count(left.undo_ref) })} <Id>{left.reason}</Id>
                </li>
              )}
            </For>
            <Show when={run.irreversible.length > 0}>
              <li>{w.irreversible({ n: count(run.irreversible.length) })}</li>
            </Show>
            <Show when={run.failed}>
              {(failed) => (
                <li>
                  {w.failed({ record: count(failed().undo_ref) })} <Id>{failed().reason}</Id>
                </li>
              )}
            </Show>
          </ul>
        </div>
      )}
    </For>
  );
}

export function UndoCard(props: { operation: Operation | null | undefined }): JSX.Element {
  const fire = useFire();
  const w = words.undoCard;
  const [list] = createResource(
    () => (fire.serves('undo') === true ? fire.reading() : false),
    () => fire.read('/fire/v1/undo')
  );
  const undoing = command<Operation>();
  const [models, setModels] = createSignal<Record<string, boolean>>({});
  const operation = (): Operation | undefined => operationOf(props.operation, 'undo');
  return (
    <Show when={fire.serves('undo') === true}>
      <Group heading={w.heading}>
        <OperationShown operation={operation()} />
        <Show when={operation()?.state === 'succeeded' && operation()?.result}>{(report) => <UndoReportShown report={report()} />}</Show>
        <Shown outcome={list()}>
          {(document) => (
            <Show when={document.runs.length > 0} fallback={<p>{w.nothing}</p>}>
              <ul class="cards">
                <For each={document.runs}>
                  {(run) => (
                    <li>
                      <p class="lead">
                        <Id>{run.run_id}</Id>
                      </p>
                      <p>{w.holds({ open: count(run.open), kept: count(run.kept) })}</p>
                      <Show when={run.may_undo}>
                        <Confirm
                          id={`undo-confirm-${run.run_id}`}
                          heading={w.confirm}
                          trigger={w.undo}
                          confirm={w.undo}
                          disabled={undoing.state().kind === 'sending'}
                          onConfirm={() => void undoing.run(() => fire.send('/fire/v1/runs/{run_id}/undo', { run_id: run.run_id }, { models: models()[run.run_id] === true }))}
                        >
                          <p>{w.removes}</p>
                          <p>
                            {w.keepsModels} <Size bytes={run.kept_bytes} />
                          </p>
                          <p>
                            <label>
                              <input
                                type="checkbox"
                                checked={models()[run.run_id] === true}
                                onChange={(event) => setModels((now) => ({ ...now, [run.run_id]: event.currentTarget.checked }))}
                              />{' '}
                              {w.alsoModels}
                            </label>
                          </p>
                        </Confirm>
                      </Show>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          )}
        </Shown>
        <SentShown state={undoing.state()} asked={w.asked} />
      </Group>
    </Show>
  );
}
