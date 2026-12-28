// SPDX-License-Identifier: Apache-2.0
// Step 10, planning again when the machine changed (spec F13, D-F13-45): `setup.rerun` says the
// hardware or a driver changed since the setup; "Plan again for this machine" sends a new run with
// the intent and the workload of the run that published the configuration, copied from its record.
// The server measures the machine again before it plans. The two hashes are fingerprints, and the
// page says nothing about what changed beyond the server's words.

import { createSignal, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import { idempotencyKey } from '../../shared/api/command';
import type { RunRecord, RunRequest, SetupState } from '../../shared/api/fire-v1.gen';
import { Term } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { Section } from '../sections/Section';
import { offered } from '../steps';
import { SentShown } from './Sent';

export function PlanAgainCard(props: { setup: SetupState | null | undefined; run: RunRecord | undefined }): JSX.Element {
  const fire = useFire();
  const w = words.planAgainCard;
  const planning = command<RunRecord>();
  const [pending, setPending] = createSignal<string>();
  const body = (): RunRequest | undefined => {
    const intent = props.run?.intent;
    if (intent === undefined || intent === null) return undefined;
    const workload = props.run?.constraints['workload'];
    return { kind: 'setup', intent, ...(typeof workload === 'string' ? { workload } : {}) };
  };
  const plan = (): void => {
    const request = body();
    if (request === undefined) return;
    const key = pending() ?? idempotencyKey();
    setPending(key);
    void planning.run(() => fire.send('/fire/v1/runs', {}, request, { idempotencyKey: key })).then((outcome) => {
      if (outcome.kind !== 'unreachable') setPending(undefined);
    });
  };
  return (
    <Section id="plan-again" heading={w.heading}>
      <Show when={props.setup?.rerun} fallback={<p>{w.unchanged}</p>}>
        {(rerun) => (
          <>
            <p class="lead">{w.changed}</p>
            <p>
              <Term name="RerunReason" word={rerun().reason} />
            </p>
            <Show when={offered(props.setup, 'plan') && body() !== undefined}>
              <p class="actions">
                <button type="button" class="primary" disabled={planning.state().kind === 'sending'} onClick={plan}>
                  {w.plan}
                </button>
              </p>
              <SentShown state={planning.state()} asked={words.whatFor.asked} />
            </Show>
          </>
        )}
      </Show>
    </Section>
  );
}
