// SPDX-License-Identifier: Apache-2.0
// Runs (spec F14, D-F14-16): every run in the server's order (oldest first) with a way to the
// newest; one run opened by the person, drawn by the setup view's own components — its record,
// its review or plan, its journal, what it measured — so that a run reads the same in both areas
// (D-F14-4). Undo for exactly the runs `GET /fire/v1/undo` marks `may_undo` (the setup view's own
// card), and carrying a setup run on where `status.setup.offers` holds `resume` for it.

import { createResource, createSignal, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import { asRunEvent, KINDS } from '../../shared/api/events';
import type { RunList } from '../../shared/api/fire-v1.gen';
import { SentShown } from '../../setup/cards/Sent';
import { UndoCard } from '../../setup/cards/Undo';
import { command } from '../../setup/fire';
import { MeasuredSection } from '../../setup/sections/Measured';
import { RunsSection } from '../../setup/sections/Runs';
import { useBoard } from '../board';
import { readable, Served } from '../parts/Served';

export function RunsPage(): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  const [open, setOpen] = createSignal<string>();
  // The list is read again when a run the list does not hold says something; the open run's
  // documents when that run does (D-F14-7).
  const [listReading, setListReading] = createSignal(0);
  const [runReading, setRunReading] = createSignal(0);
  const [runs] = createResource(
    () => (fire.serves('runs') === true ? `${fire.reading()} ${listReading()}` : false),
    () => fire.read('/fire/v1/runs')
  );
  const listed = (): RunList | undefined => {
    const outcome = runs();
    return outcome?.kind === 'document' ? outcome.document : undefined;
  };
  for (const name of KINDS) {
    board.on(name, (event) => {
      const said = asRunEvent(event);
      if (said === undefined) return;
      if (listed()?.runs.some((run) => run.run_id === said.run_id) !== true) setListReading((n) => n + 1);
      else if (said.run_id === open()) setRunReading((n) => n + 1);
    });
  }

  const key = (): false | { runId: string; at: string } => {
    const runId = open();
    return runId === undefined ? false : { runId, at: `${fire.reading()} ${runReading()}` };
  };
  const [run] = createResource(key, ({ runId }) => fire.read('/fire/v1/runs/{run_id}', { run_id: runId }));
  const [plan] = createResource(key, ({ runId }) => fire.read('/fire/v1/runs/{run_id}/plan', { run_id: runId }));
  const [review] = createResource(key, ({ runId }) => fire.read('/fire/v1/runs/{run_id}/review', { run_id: runId }));
  const [journal] = createResource(key, ({ runId }) => fire.read('/fire/v1/runs/{run_id}/journal', { run_id: runId }));
  const [tuning] = createResource(
    () => (fire.serves('run_tuning') === true ? key() : false),
    ({ runId }) => fire.read('/fire/v1/runs/{run_id}/tuning', { run_id: runId })
  );
  const [bench] = createResource(
    () => (fire.serves('run_bench') === true ? key() : false),
    ({ runId }) => fire.read('/fire/v1/runs/{run_id}/bench', { run_id: runId })
  );
  const [services] = createResource(
    () => readable(fire.serves, 'services', fire.reading),
    () => fire.read('/fire/v1/services')
  );
  const [active] = createResource(
    () => readable(fire.serves, 'active', fire.reading),
    () => fire.read('/fire/v1/active')
  );

  const newest = (): string | undefined => listed()?.runs.at(-1)?.run_id;
  // Carrying on is offered for the setup run the status names, and for no other (F12 D-F12-65).
  const resumable = (): string | undefined => {
    const setup = board.document()?.setup;
    return setup !== null && setup !== undefined && setup.offers.includes('resume') && setup.run_id === open() ? (setup.run_id ?? undefined) : undefined;
  };
  const resuming = command<unknown>();

  return (
    <Served feature="runs">
      <Show when={newest()}>
        {(runId) => (
          <p class="actions">
            <button type="button" onClick={() => setOpen(runId())}>
              {words.runs.newest}
            </button>
          </p>
        )}
      </Show>
      <RunsSection runs={runs()} openRun={open()} onOpen={setOpen} run={run()} plan={plan()} review={review()} journal={journal()} />
      <Show when={resumable()}>
        {(runId) => (
          <>
            <p class="actions">
              <button
                type="button"
                disabled={resuming.state().kind === 'sending'}
                onClick={() => void resuming.run(() => fire.send('/fire/v1/runs/{run_id}/resume', { run_id: runId() }, null))}
              >
                {words.runs.resume}
              </button>
            </p>
            <SentShown state={resuming.state()} asked={words.runs.resumeAsked} />
          </>
        )}
      </Show>
      <Show when={open() !== undefined}>
        <MeasuredSection
          served={fire.serves('run_tuning')}
          runOpen={open() !== undefined}
          servesServing={fire.serves('services')}
          tuning={tuning()}
          bench={bench()}
          services={services()}
          active={active()}
        />
      </Show>
      <UndoCard operation={board.document()?.operation} />
    </Served>
  );
}
