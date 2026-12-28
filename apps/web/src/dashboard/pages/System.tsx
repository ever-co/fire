// SPDX-License-Identifier: Apache-2.0
// GPU and system (spec F14, D-F14-13): what the devices are, from `GET /fire/v1/machine`, drawn by
// the setup view's own component; and how they are used over time, from F18's series where this Fire
// serves them (`AR-F18-F14-1`): the processor busy, memory available and total, and the models
// volume's free space; per graphics processor, by its stable id and name, busy, memory used and total,
// temperature and power. Three ranges, each asked of the server, which chooses its step: the last
// fifteen minutes — grown by `sample` events, which make no request — the last day and the last
// thirty days. A machine with no graphics processor says so and draws the rest.

import { batch, createMemo, createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { MachineProfile, Sample, SeriesDocument, SeriesMetric } from '../../shared/api/fire-v1.gen';
import { Id, Shown, Value } from '../../shared/ui/pieces';
import { MachineSection } from '../../setup/sections/Machine';
import { Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { Chart, unitOf, type Line } from '../parts/Chart';
import { figureOf, RANGES, windowOf, type Range } from '../parts/series';
import { readable, Served } from '../parts/Served';

const w = words.system;

/** One chart's series: the metrics of one unit, and the device they are of, if any. */
interface Group {
  caption: string;
  metrics: SeriesMetric[];
  device?: string | undefined;
}

/** One chart: its series read for the range, and in the live range grown by each `sample` event. */
function SeriesChart(props: { group: Group; range: Range; asked: Date }): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  // Keyed by a string, so that the same reading of the same range is one request however often status is read.
  const [read] = createResource(
    () => {
      const reading = readable(fire.serves, 'telemetry_series', fire.reading);
      return reading === false ? false : `${String(reading)} ${props.range} ${props.asked.toISOString()}`;
    },
    async () => {
      const window = windowOf(props.range, props.asked);
      return Promise.all(
        props.group.metrics.map((metric) =>
          fire.read('/fire/v1/telemetry/series', {}, { metric, ...window, ...(props.group.device === undefined ? {} : { device: props.group.device }) })
        )
      );
    }
  );
  // Live: each `sample` event is the newest point of each series, appended; no request is made.
  const [grown, setGrown] = createSignal<[string, number][][]>(props.group.metrics.map(() => []));
  board.on('sample', (event) => {
    if (props.range !== 'live') return;
    try {
      const sample = JSON.parse(event.data) as Sample;
      setGrown((now) =>
        props.group.metrics.map((metric, index) => {
          const value = figureOf(sample, metric, props.group.device);
          const before = now[index] ?? [];
          return value === undefined ? before : [...before, [sample.at, value] as [string, number]];
        })
      );
    } catch {
      // A sample that cannot be read adds nothing.
    }
  });
  const lines = (documents: SeriesDocument[]): Line[] =>
    documents.map((document, index) => ({
      label: words.metrics[document.metric],
      points: [...document.points, ...(grown()[index] ?? [])],
      step_s: document.step_s
    }));
  const outcome = () => {
    const all = read();
    if (all === undefined) return undefined;
    const refused = all.find((one) => one.kind !== 'document');
    if (refused !== undefined) return refused;
    return { kind: 'document' as const, document: all.map((one) => (one.kind === 'document' ? one.document : undefined)).filter((one): one is SeriesDocument => one !== undefined) };
  };
  return (
    <Shown outcome={outcome()}>
      {(documents) => <Chart lines={lines(documents)} unit={unitOf(props.group.metrics[0] ?? 'cpu.busy_percent')} caption={props.group.caption} range={w.ranges[props.range]} />}
    </Shown>
  );
}

/** The machine's charts, then each graphics processor's. */
export function groupsOf(machine: MachineProfile | undefined): { heading: string; id?: string; groups: Group[] }[] {
  const ofMachine = {
    heading: w.machine,
    groups: [
      { caption: w.cpu, metrics: ['cpu.busy_percent'] as SeriesMetric[] },
      { caption: w.memory, metrics: ['memory.available_bytes', 'memory.total_bytes'] as SeriesMetric[] },
      { caption: w.storage, metrics: ['storage.models_free_bytes'] as SeriesMetric[] }
    ]
  };
  const ofDevices = (machine?.gpus ?? []).map((gpu) => ({
    heading: gpu.name ?? gpu.id,
    id: gpu.id,
    groups: [
      { caption: w.deviceBusy, metrics: ['device.utilization_percent'] as SeriesMetric[], device: gpu.id },
      { caption: w.deviceMemory, metrics: ['device.memory_used_bytes', 'device.memory_total_bytes'] as SeriesMetric[], device: gpu.id },
      { caption: w.temperature, metrics: ['device.temperature_celsius'] as SeriesMetric[], device: gpu.id },
      { caption: w.power, metrics: ['device.power_watts'] as SeriesMetric[], device: gpu.id }
    ]
  }));
  return [ofMachine, ...ofDevices];
}

export function SystemPage(): JSX.Element {
  const board = useBoard();
  const [machine] = createResource(
    () => readable(board.fire.serves, 'machine', board.fire.reading),
    () => board.fire.read('/fire/v1/machine')
  );
  const [range, setRange] = createSignal<Range>('live');
  const [asked, setAsked] = createSignal(new Date());
  // One change: the range and the moment it was asked at, so that each chart reads once for it.
  const choose = (chosen: Range): void =>
    batch(() => {
      setAsked(new Date());
      setRange(chosen);
    });
  const profile = (): MachineProfile | undefined => {
    const outcome = machine();
    return outcome?.kind === 'document' ? outcome.document : undefined;
  };
  // The charts are laid out once the machine has answered, so that no chart is drawn — and read — twice.
  const parts = createMemo(() => (machine() === undefined && board.fire.serves('machine') === true ? [] : groupsOf(profile())));
  return (
    <>
      <Section id="system-series" heading={w.heading} intro={w.intro}>
        <Served feature="telemetry_series">
          <div class="actions" role="group" aria-label={w.rangeLabel}>
            <For each={RANGES}>
              {(one) => (
                <button type="button" aria-pressed={range() === one} onClick={() => choose(one)}>
                  {w.ranges[one]}
                </button>
              )}
            </For>
          </div>
          <Show when={profile() !== undefined && (profile()?.gpus ?? []).length === 0}>
            <p>{w.noGpu}</p>
          </Show>
          <For each={parts()}>
            {(part) => (
              <section class="series-part">
                <h3>
                  <Show when={part.id} fallback={part.heading}>
                    {(id) => (
                      <>
                        <Value>{part.heading}</Value> · <Id>{id()}</Id>
                      </>
                    )}
                  </Show>
                </h3>
                <For each={part.groups}>
                  {(group) => (
                    <Show when={range()} keyed>
                      {(chosen) => <SeriesChart group={group} range={chosen} asked={asked()} />}
                    </Show>
                  )}
                </For>
              </section>
            )}
          </For>
        </Served>
      </Section>
      <Served feature="machine">
        <MachineSection machine={machine()} />
      </Served>
    </>
  );
}
