// SPDX-License-Identifier: Apache-2.0
// Step 8, what was measured (spec F13, D-F13-42): the tuning and the benchmark of D-F13-28, beside
// the plan's estimate with its evidence first, and the calibration — per engine, backend and
// device, what was calibrated, from which record, and when, in the document's words. Two figures
// side by side, and no ratio, difference or verdict the page worked out.

import { createResource, For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { ActiveConfig, RunBench, Services, Tuning } from '../../shared/api/fire-v1.gen';
import { figure } from '../../shared/format';
import { Id, Moment, Shown, Size, Term } from '../../shared/ui/pieces';
import { useFire } from '../fire';
import { MeasuredSection } from '../sections/Measured';
import { Group } from '../sections/Section';

function Calibration(): JSX.Element {
  const fire = useFire();
  const w = words.measuredCard;
  const [calibration] = createResource(
    () => (fire.serves('calibration') === true ? fire.reading() : false),
    () => fire.read('/fire/v1/machine/calibration')
  );
  return (
    <Group heading={w.calibrationHeading}>
      <Show when={fire.serves('calibration') === true} fallback={<p class="quiet">{w.calibrationNotServed}</p>}>
        {/* No calibration yet is the normal "none", not a fault: the sentence alone (D-F13-86). */}
        <Shown outcome={calibration()} none={(refusal) => (refusal.code === 'not_found' ? w.notCalibrated : undefined)}>
          {(document) => (
            <>
              <p>
                {w.updated} <Moment at={document.updated} />
              </p>
              <ul class="cards">
                <For each={document.speeds}>
                  {(speed) => (
                    <li>
                      <p class="lead">
                        <Id>{speed.engine}</Id>
                        <Show when={speed.backend}>
                          {(backend) => (
                            <>
                              {', '}
                              <Term name="Backend" word={backend()} />
                            </>
                          )}
                        </Show>
                        {', '}
                        <For each={speed.devices}>{(device) => <Id>{device}</Id>}</For>
                      </p>
                      <ul class="plain">
                        <For each={speed.observations}>
                          {(seen) => (
                            <li>
                              {w.observation({ measured: figure(seen.measured_tps), prior: figure(seen.prior_tps) })} <Id>{seen.record_id}</Id>
                            </li>
                          )}
                        </For>
                      </ul>
                    </li>
                  )}
                </For>
                <For each={document.buffers}>
                  {(buffer) => (
                    <li>
                      <p class="lead">
                        <Id>{buffer.engine}</Id>
                        <Show when={buffer.backend}>
                          {(backend) => (
                            <>
                              {', '}
                              <Term name="Backend" word={backend()} />
                            </>
                          )}
                        </Show>
                      </p>
                      <p>
                        {w.buffers} <Size bytes={buffer.bytes} />
                      </p>
                    </li>
                  )}
                </For>
              </ul>
            </>
          )}
        </Shown>
      </Show>
    </Group>
  );
}

export function MeasuredCard(props: {
  served: boolean | undefined;
  runOpen: boolean;
  servesServing: boolean | undefined;
  tuning: Outcome<Tuning> | undefined;
  bench: Outcome<RunBench> | undefined;
  services: Outcome<Services> | undefined;
  active: Outcome<ActiveConfig> | undefined;
}): JSX.Element {
  return (
    <>
      <MeasuredSection {...props} />
      <Calibration />
    </>
  );
}
