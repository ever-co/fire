// SPDX-License-Identifier: Apache-2.0
// Step 4, this machine (spec F13, D-F13-36, D-F13-60): the machine card, which says when what it
// shows is a quick look and a plan will measure first; "Measure this machine"; and, where the
// machine has more than one device, the device a plan is for — the one the knowledge base's rules
// choose marked as such, another one the person's pick. The page judges nothing about a device:
// one the server refuses comes back with the server's sentence.

import { For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { HardwareClass, MachineProfile, Measurement, Operation, RunRecord } from '../../shared/api/fire-v1.gen';
import { figure } from '../../shared/format';
import { Id, Moment, Size, Term, Theirs, Value } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { MachineSection } from '../sections/Machine';
import { Group } from '../sections/Section';
import { OperationShown, operationOf } from './Operation';
import { SentShown } from './Sent';

/** The id a plan request gives the processor (spec F12, D-F12-80). */
export const PROCESSOR = 'cpu';

/** One device a plan could be pinned to, as the profile names it. */
export interface Device {
  id: string;
  name: string | null;
  memory: number | null;
}

/** The devices of a profile: each card, then the processor with the main memory. */
export function devicesOf(machine: MachineProfile): Device[] {
  return [
    ...machine.gpus.map((gpu) => ({ id: gpu.id, name: gpu.name, memory: gpu.vram_total_bytes })),
    { id: PROCESSOR, name: machine.cpu.model, memory: machine.memory.total_bytes }
  ];
}

/** A measured figure with its unit: bytes as a size, any other unit as the contract's word for it (D-F13-36). */
function MeasuredValue(props: { value: number; unit: Measurement['unit'] }): JSX.Element {
  return (
    <Show when={props.unit !== 'bytes'} fallback={<Size bytes={props.value} />}>
      {figure(props.value)} <Term name="MeasurementUnit" word={props.unit} />
    </Show>
  );
}

/** "Measure this machine": `POST /fire/v1/machine/profile`, where the server serves it (D-F13-36). */
export function MeasureButton(props: { operation: Operation | null | undefined }): JSX.Element {
  const fire = useFire();
  const w = words.machineCard;
  const measuring = command<Operation>();
  return (
    <Show when={fire.serves('profile_save') === true}>
      <p class="actions">
        <button
          type="button"
          disabled={props.operation?.state === 'running' || measuring.state().kind === 'sending'}
          onClick={() => void measuring.run(() => fire.send('/fire/v1/machine/profile', {}, null))}
        >
          {w.measure}
        </button>
      </p>
      <SentShown state={measuring.state()} asked={w.asked} />
    </Show>
  );
}

export function MachineCard(props: {
  machine: Outcome<MachineProfile> | undefined;
  hardwareClass: Outcome<HardwareClass> | undefined;
  classServed: boolean | undefined;
  profileSaved: boolean;
  operation: Operation | null | undefined;
  run: RunRecord | undefined;
  device: string | undefined;
  onDevice: (device: string) => void;
}): JSX.Element {
  const w = words.machineCard;
  const best = (): string | null | undefined => (props.hardwareClass?.kind === 'document' ? props.hardwareClass.document.best_device_id : undefined);
  const devices = (): Device[] => (props.machine?.kind === 'document' ? devicesOf(props.machine.document) : []);
  const plannedOn = (): string | undefined => {
    const device = props.run?.constraints['device'];
    return typeof device === 'string' ? device : undefined;
  };
  return (
    <>
      <Show when={!props.profileSaved}>
        <p class="notice" data-kind="missing">
          {w.quickLook}
        </p>
      </Show>
      <MeasureButton operation={props.operation} />
      <OperationShown operation={operationOf(props.operation, 'profile_save')} />

      <Show when={devices().length > 1}>
        <Group heading={w.deviceHeading}>
          <fieldset>
            <legend>{w.deviceLegend}</legend>
            <ul class="choices">
              <For each={devices()}>
                {(device) => (
                  <li>
                    <label>
                      <input
                        type="radio"
                        name="device"
                        value={device.id}
                        checked={(props.device ?? best()) === device.id}
                        onChange={() => props.onDevice(device.id)}
                      />
                      <span class="word">
                        <Show when={device.name} fallback={<Id>{device.id}</Id>}>
                          {(name) => <Value>{name()}</Value>}
                        </Show>
                      </span>{' '}
                      <span class="quiet">
                        <Size bytes={device.memory} />
                      </span>
                      <Show when={best() === device.id}>
                        {' '}
                        <strong>{w.bestMark}</strong>
                      </Show>
                    </label>
                  </li>
                )}
              </For>
            </ul>
          </fieldset>
          <p class="quiet">{w.deviceWhy}</p>
          <Show when={plannedOn()}>
            {(device) => (
              <p>
                {w.plannedOn} <Id>{device()}</Id>
              </p>
            )}
          </Show>
        </Group>
      </Show>

      <Show when={props.machine?.kind === 'document' ? props.machine.document.measurements : undefined}>
        {(measured) => (
          <Group heading={w.measuredHeading}>
            <p>
              {w.measuredAt} <Moment at={measured().taken_at} />
            </p>
            <ul class="plain">
              <For each={measured().entries}>
                {(entry) => (
                  <li>
                    <Term name="MeasurementKind" word={entry.kind} />: <MeasuredValue value={entry.value} unit={entry.unit} />
                    <Show when={entry.device_id}>
                      {(device) => (
                        <>
                          {', '}
                          {w.measuredOn} <Id>{device()}</Id>
                        </>
                      )}
                    </Show>
                    <Show when={entry.note}>
                      {(note) => (
                        <p class="quiet">
                          <Theirs>{note()}</Theirs>
                        </p>
                      )}
                    </Show>
                  </li>
                )}
              </For>
            </ul>
          </Group>
        )}
      </Show>
      <MachineSection machine={props.machine} hardwareClass={props.hardwareClass} classServed={props.classServed} />
    </>
  );
}
