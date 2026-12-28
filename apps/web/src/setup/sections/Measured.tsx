// SPDX-License-Identifier: Apache-2.0
// What was measured: the open run's tuning and its benchmark's figures beside the plan's
// estimate, and what the server is serving (spec F13, D-F13-28; spec F06, D-F06-38).
//
// The chart is drawn here, in SVG, from the run's own `tuning.json`: one bar per configuration
// tried, its spread from the benchmark record it was measured in, the plan's own figure as a
// line, the configuration kept marked. A configuration that failed or was cut has no figure, and
// is drawn as a mark with its word — never as a bar of nought.

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { Absent, ActiveConfig, BenchRecord, RunBench, Services, TestRecord, Tuning, TuningRow } from '../../shared/api/fire-v1.gen';
import { count, figure } from '../../shared/format';
import { Fact, Facts, Id, Prose, Shown, Term, Theirs, Value } from '../../shared/ui/pieces';
import { words } from '../../i18n/locale';
import { Group, Section } from './Section';

const HEIGHT = 248;
const MARGIN = { top: 44, right: 16, bottom: 44, left: 56 };
const PLOT_H = HEIGHT - MARGIN.top - MARGIN.bottom;

/** A configuration's knobs, as a person reads them. */
function knobs(configuration: Record<string, unknown>): string {
  return Object.entries(configuration)
    .map(([knob, value]) => `${knob} ${String(value)}`)
    .join(', ');
}

/** The spread of a row's generation figure: the standard deviation its benchmark record states. */
function spreadOf(row: TuningRow, records: BenchRecord[]): number | undefined {
  const record = records.find((one) => one.record_id === row.record_id);
  const tg = record?.row?.measurements.find((measurement) => measurement.test === 'tg');
  return tg?.std ?? undefined;
}

export function TuningChart(props: { tuning: Tuning; records: BenchRecord[] }): JSX.Element {
  const w = words.measured;
  const rows = (): TuningRow[] => props.tuning.rows;
  const values = (): number[] => [
    ...rows().flatMap((row) => (row.value === undefined || row.value === null ? [] : [row.value + (spreadOf(row, props.records) ?? 0)])),
    ...(props.tuning.base_value === undefined || props.tuning.base_value === null ? [] : [props.tuning.base_value])
  ];
  const top = (): number => Math.max(1, ...values()) * 1.1;
  const y = (value: number): number => MARGIN.top + PLOT_H - (value / top()) * PLOT_H;
  const width = (): number => Math.max(640, MARGIN.left + MARGIN.right + 84 * rows().length);
  const slot = (): number => (width() - MARGIN.left - MARGIN.right) / Math.max(1, rows().length);
  const x = (position: number): number => MARGIN.left + position * slot() + slot() * 0.2;
  const barWidth = (): number => slot() * 0.6;

  return (
    <figure class="tuning-chart">
      <svg viewBox={`0 0 ${String(width())} ${String(HEIGHT)}`} role="img" aria-labelledby="tuning-chart-caption">
        <line class="axis" x1={MARGIN.left} y1={MARGIN.top + PLOT_H} x2={width() - MARGIN.right} y2={MARGIN.top + PLOT_H} />
        <line class="axis" x1={MARGIN.left} y1={MARGIN.top} x2={MARGIN.left} y2={MARGIN.top + PLOT_H} />
        <text class="tick" x={MARGIN.left - 6} y={y(top()) + 4} text-anchor="end">
          {figure(top())}
        </text>
        <text class="tick" x={MARGIN.left - 6} y={MARGIN.top + PLOT_H + 4} text-anchor="end">
          0
        </text>
        <For each={rows()}>
          {(row) => {
            const centre = (): number => x(row.position) + barWidth() / 2;
            const spread = (): number | undefined => spreadOf(row, props.records);
            return (
              <g class={`trial ${row.outcome}`} data-position={row.position}>
                <title lang="zxx">{knobs(row.knobs)}</title>
                <Show
                  when={row.value}
                  fallback={
                    <text class="no-figure" x={centre()} y={MARGIN.top + PLOT_H - 6} text-anchor="middle">
                      {row.outcome === 'cut' ? w.cut : w.failed}
                    </text>
                  }
                >
                  {(value) => (
                    <>
                      <rect x={x(row.position)} y={y(value())} width={barWidth()} height={MARGIN.top + PLOT_H - y(value())} />
                      <Show when={spread()}>
                        {(std) => (
                          <line
                            class="spread"
                            x1={centre()}
                            x2={centre()}
                            y1={y(value() + std())}
                            y2={y(Math.max(0, value() - std()))}
                          />
                        )}
                      </Show>
                      <text class="value" x={centre()} y={y(value() + (spread() ?? 0)) - 6} text-anchor="middle">
                        {figure(value())}
                      </text>
                    </>
                  )}
                </Show>
                <text class="trial-number" x={centre()} y={MARGIN.top + PLOT_H + 16} text-anchor="middle">
                  {count(row.position + 1)}
                </text>
                <Show when={row.outcome === 'kept'}>
                  <text class="kept-mark" x={centre()} y={MARGIN.top + PLOT_H + 32} text-anchor="middle">
                    {w.keptMark}
                  </text>
                </Show>
              </g>
            );
          }}
        </For>
        <Show when={props.tuning.base_value}>
          {(base) => (
            <g class="base">
              <line x1={MARGIN.left} x2={width() - MARGIN.right} y1={y(base())} y2={y(base())} />
              <line x1={MARGIN.left} x2={MARGIN.left + 28} y1={16} y2={16} />
              <text x={MARGIN.left + 36} y={20}>
                {w.baseFigure({ n: figure(base()) })}
              </text>
            </g>
          )}
        </Show>
      </svg>
      <figcaption id="tuning-chart-caption">{w.chartCaption({ unit: <Value>{props.tuning.unit}</Value> })}</figcaption>
      <table class="trials">
        <caption>{w.tableCaption}</caption>
        <thead>
          <tr>
            <th scope="col">{w.configuration}</th>
            <th scope="col">{w.figure({ unit: <Value>{props.tuning.unit}</Value> })}</th>
            <th scope="col">{w.spread}</th>
            <th scope="col">{w.outcome}</th>
          </tr>
        </thead>
        <tbody>
          <tr class="base-row">
            <td>{w.baseSetting({ setting: <Value>{knobs(props.tuning.base)}</Value> })}</td>
            <td>{props.tuning.base_value === undefined || props.tuning.base_value === null ? w.notMeasured : figure(props.tuning.base_value)}</td>
            <td />
            <td />
          </tr>
          <For each={rows()}>
            {(row) => (
              <tr data-outcome={row.outcome}>
                <th scope="row">
                  <strong class="trial-number">{count(row.position + 1)}</strong>{' '}
                  <Value>{knobs(row.knobs)}</Value>
                </th>
                <td>{row.value === undefined || row.value === null ? w.noFigure : figure(row.value)}</td>
                <td>{(() => {
                  const std = spreadOf(row, props.records);
                  return std === undefined ? '' : `± ${figure(std)}`;
                })()}</td>
                <td>
                  <Term name="TrialOutcome" word={row.outcome} />
                  <Show when={row.code}>
                    {(code) => (
                      <>
                        {' ('}
                        <Id>{code()}</Id>
                        {')'}
                      </>
                    )}
                  </Show>
                </td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
    </figure>
  );
}

/** The tests of a record that have no figure, each with the reason the record states (D-F13-94). */
function absentOf(record: BenchRecord): TestRecord[] {
  return record.tests.filter((test) => test.absent !== undefined && test.absent !== null);
}

/**
 * Whether a record's figures count: what the profile requires of the machine held, or it requires
 * nothing (spec F06, D-F06-104). A requirement that did not hold, or could not be judged, counts for
 * nothing — and holds no setup.
 */
function counts(record: BenchRecord): boolean {
  return record.require.held === 'held' || record.require.held === 'not_required';
}

/** The benchmark's generation figure beside the plan's estimate, with the estimate's evidence. */
export function BenchFigures(props: { records: BenchRecord[] }): JSX.Element {
  const w = words.measured;
  const withAbsent = (): BenchRecord[] => props.records.filter((record) => absentOf(record).length > 0);
  const notCounted = (): number => props.records.filter((record) => !counts(record)).length;
  return (
    <Show when={props.records.length > 0} fallback={<p>{w.noBench}</p>}>
      <table class="bench">
        <caption>{w.benchCaption}</caption>
        <thead>
          <tr>
            <th scope="col">{w.record}</th>
            <th scope="col">{w.measuredTg}</th>
            <th scope="col">{w.estimated}</th>
            <th scope="col">{w.level}</th>
            <th scope="col">{w.requirement}</th>
          </tr>
        </thead>
        <tbody>
          <For each={props.records}>
            {(record) => {
              const tg = record.row?.measurements.find((measurement) => measurement.test === 'tg');
              // Why the generation test has no figure, as the record states it (D-F13-94).
              const why = record.tests.find((test) => test.test === 'tg')?.absent ?? undefined;
              const estimate = record.row?.estimate_at_time;
              return (
                <tr>
                  <td>
                    <Id>{record.record_id}</Id>
                  </td>
                  <td>
                    <Show when={tg?.tps !== undefined && tg.tps !== null} fallback={<NoFigure why={why} />}>
                      {`${figure(tg?.tps ?? 0)}${tg?.std === undefined || tg.std === null ? '' : ` ± ${figure(tg.std)}`}`}
                    </Show>
                  </td>
                  <td>{estimate?.tg_d0 === undefined || estimate.tg_d0 === null ? w.noEstimate : figure(estimate.tg_d0)}</td>
                  <td>
                    <Term name="EstimateLevel" word={estimate?.level} />
                  </td>
                  <td>
                    <Term name="Held" word={record.require.held} />
                  </td>
                </tr>
              );
            }}
          </For>
        </tbody>
      </table>
      {/* What a measurement that does not count does to the setup: nothing, said (D-F06-104). */}
      <Show when={notCounted() > 0}>
        <p class="caveat" data-kind="not-counted">
          {w.notCounted({ n: count(notCounted()), count: notCounted() })}
        </p>
      </Show>
      {/* Every test the benchmark's requests gave no figure for, with the contract's sentence for why. */}
      <Show when={withAbsent().length > 0}>
        <div class="absent">
          <p>{w.absentIntro}</p>
          <For each={withAbsent()}>
            {(record) => (
              <>
                <Show when={props.records.length > 1}>
                  <p class="lead">
                    <Id>{record.record_id}</Id>
                  </p>
                </Show>
                <ul class="plain">
                  <For each={absentOf(record)}>
                    {(test) => (
                      <li data-test={test.test}>
                        <p class="lead">
                          <Term name="TestKind" word={test.test} />
                        </p>
                        <p>
                          <Term name="Absent" word={test.absent} />
                        </p>
                      </li>
                    )}
                  </For>
                </ul>
              </>
            )}
          </For>
        </div>
      </Show>
    </Show>
  );
}

/** "No figure", and the code the record gives for it when it gives one; its sentence is listed under the table. */
function NoFigure(props: { why: Absent | undefined }): JSX.Element {
  return (
    <>
      {words.measured.noFigure}
      <Show when={props.why}>
        {(why) => (
          <>
            {' ('}
            <Id>{why()}</Id>
            {')'}
          </>
        )}
      </Show>
    </>
  );
}

export function MeasuredSection(props: {
  /** Whether the server serves a run's measurements. `undefined`: its status is being read. */
  served: boolean | undefined;
  /** Whether a run is open to read them of. */
  runOpen: boolean;
  /** Whether the server serves what it is serving. */
  servesServing: boolean | undefined;
  tuning: Outcome<Tuning> | undefined;
  bench: Outcome<RunBench> | undefined;
  services: Outcome<Services> | undefined;
  active: Outcome<ActiveConfig> | undefined;
}): JSX.Element {
  const w = words.measured;
  const records = (): BenchRecord[] => (props.bench?.kind === 'document' ? props.bench.document.records : []);
  return (
    <Section id="measured" heading={w.heading} intro={w.intro}>
      <Show when={props.served === true} fallback={props.served === false ? <p>{w.notServed}</p> : null}>
        <Show when={props.runOpen} fallback={<p>{w.noRun}</p>}>
        <Group heading={w.tuningHeading}>
          <Show when={props.tuning?.kind !== 'refused' || props.tuning.refusal.code !== 'not_found'} fallback={<p>{w.notTuned}</p>}>
            <Shown outcome={props.tuning}>
              {(tuning) => (
                <>
                  <Facts>
                    <Fact label={w.status}>
                      <Term name="TuningStatus" word={tuning.status} />
                    </Fact>
                    <Fact label={w.budget}>{tuning.budget_seconds === undefined || tuning.budget_seconds === null ? w.noBudget : w.seconds({ n: figure(tuning.budget_seconds) })}</Fact>
                    <Fact label={w.why}>
                      <Theirs>
                        <Prose text={tuning.why} />
                      </Theirs>
                    </Fact>
                  </Facts>
                  <TuningChart tuning={tuning} records={records()} />
                </>
              )}
            </Shown>
          </Show>
        </Group>
        <Group heading={w.benchHeading}>
          <Shown outcome={props.bench}>{(bench) => <BenchFigures records={bench.records} />}</Shown>
        </Group>
        </Show>
      </Show>
      <Show when={props.servesServing === true}>
      <Group heading={w.servingHeading}>
        <Shown outcome={props.services}>
          {(services) => (
            <Show when={services.services.length > 0} fallback={<p>{w.noServices}</p>}>
              <ul class="services">
                <For each={services.services}>
                  {(service) => (
                    <li>
                      <Id>{service.model}</Id> — <Term name="ServiceState" word={service.state} />
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          )}
        </Shown>
        <Show when={props.active?.kind !== 'refused' || props.active.refusal.code !== 'not_found'} fallback={<p>{w.nothingActive}</p>}>
          <Shown outcome={props.active}>
            {(active) => (
              <ul class="active">
                <For each={active.slots}>
                  {(slot) => (
                    <li>
                      <Value>{slot.slot}</Value>
                      {': '}
                      <Id>{slot.model}</Id>
                      {slot.resident ? ` — ${w.resident}` : ` — ${w.onDemand}`}
                    </li>
                  )}
                </For>
              </ul>
            )}
          </Shown>
        </Show>
      </Group>
      </Show>
    </Section>
  );
}
