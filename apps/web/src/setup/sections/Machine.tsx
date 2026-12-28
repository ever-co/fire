// SPDX-License-Identifier: Apache-2.0
// This machine: what `GET /fire/v1/machine` says (spec F13, D-F13-5).
//
// The document is the probe's profile. The hardware class is not the probe's to work out, so it
// is drawn only when the document carries its `summary`; until a resource serves one, the page
// says that it does not (spec F13, §6.4).

import { For, Show, type JSX } from 'solid-js';

import type { Outcome } from '../../shared/api/client';
import type { DerivedSummary, HardwareClass, MachineProfile, NowNominal } from '../../shared/api/fire-v1.gen';
import { count, figure } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Moment, Prose, Shown, Size, Term, Theirs, Value, YesNo } from '../../shared/ui/pieces';
import { common, words } from '../../i18n/locale';
import { Group, Heading, Section } from './Section';

const w = words.machine;

function Gibibytes(props: { value: number | null }): JSX.Element {
  return (
    <Maybe value={props.value}>
      {(value) => (
        <>
          {figure(value)} {w.gibibytes}
        </>
      )}
    </Maybe>
  );
}

function Usable(props: { label: string; pick: (figure: NowNominal) => number | null; summary: DerivedSummary }): JSX.Element {
  const memory = (): DerivedSummary['usable_model_memory_gib'] => props.summary.usable_model_memory_gib;
  return (
    <Fact label={props.label}>
      <ul class="plain">
        <li>
          <Gibibytes value={props.pick(memory().best_gpu)} /> {w.onBestGraphics}
        </li>
        <li>
          <Gibibytes value={props.pick(memory().cpu_ram)} /> {w.inMainMemory}
        </li>
        <li>
          <Gibibytes value={props.pick(memory().unified)} /> {w.unified}
        </li>
      </ul>
    </Fact>
  );
}

/**
 * The hardware class, from its own resource: what one release's rules make of the machine, with
 * that release, the rules' version, which profile was judged and any warning the rules raised.
 */
function ClassShown(props: { one: HardwareClass }): JSX.Element {
  const one = (): HardwareClass => props.one;
  return (
    <>
      <Facts>
        <Fact label={w.class}>
          <Maybe value={one().hardware_class}>{(name) => <Id>{name}</Id>}</Maybe>
        </Fact>
        <Fact label={w.tier}>
          <Term name="Tier" word={one().tier} />
        </Fact>
        <Fact label={w.tags}>{one().tags.length === 0 ? common.none : <Value>{one().tags.join(', ')}</Value>}</Fact>
        <Fact label={w.bestDevice}>
          <Maybe value={one().best_device_id}>{(id) => <Id>{id}</Id>}</Maybe>
        </Fact>
        <Fact label={w.usable}>
          <Size bytes={one().usable_model_memory_bytes} />
          <Show when={one().usable_model_memory_rule}>
            {(rule) => (
              <span class="quiet">
                {' '}
                {w.byRule} <Id>{rule()}</Id>
              </span>
            )}
          </Show>
        </Fact>
        <Fact label={w.derivedWith}>
          {count(one().release)}
          <span class="quiet">
            {', '}
            {w.rulesVersion} {count(one().rules_version)}
          </span>
        </Fact>
        <Fact label={w.judgedProfile}>
          {'file' in one().profile ? (
            <>
              {w.savedProfile} <Moment at={(one().profile as { file: { captured_at: string } }).file.captured_at} />
            </>
          ) : (
            <>
              {w.probedProfile} <Term name="ProbeDepth" word={(one().profile as { probed: { depth: string } }).probed.depth} />
            </>
          )}
        </Fact>
      </Facts>
      <p class="lead">{w.classWarnings}</p>
      <Show when={one().warnings.length > 0} fallback={<p>{w.noClassWarnings}</p>}>
        <ul class="reasons">
          <For each={one().warnings}>
            {(warning) => (
              <li>
                <Id>{warning.code}</Id>:{' '}
                <Theirs>
                  <Prose text={warning.detail} />
                </Theirs>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </>
  );
}

function SummaryShown(props: { summary: DerivedSummary | null | undefined }): JSX.Element {
  return (
    <Group heading={w.classHeading}>
      <Show
        when={props.summary}
        fallback={
          <p class="notice" data-kind="missing">
            <Prose text={w.classMissing} />
          </p>
        }
      >
        {(summary) => (
          <Facts>
            <Fact label={w.class}>
              <Maybe value={summary().hardware_class}>{(name) => <Id>{name}</Id>}</Maybe>
            </Fact>
            <Fact label={w.tags}>{summary().tags.length === 0 ? common.none : <Value>{summary().tags.join(', ')}</Value>}</Fact>
            <Fact label={w.bestDevice}>
              <Maybe value={summary().best_device_id}>{(id) => <Id>{id}</Id>}</Maybe>
            </Fact>
            <Usable label={w.usableNow} pick={(one) => one.now} summary={summary()} />
            <Usable label={w.usableNominal} pick={(one) => one.nominal} summary={summary()} />
            <Fact label={w.usableBackends}>
              {summary().usable_backends.length === 0 ? common.none : <Value>{summary().usable_backends.join(', ')}</Value>}
            </Fact>
            <Fact label={w.blockedBackends}>
              <Show when={summary().blocked_backends.length > 0} fallback={common.none}>
                <ul class="plain">
                  <For each={summary().blocked_backends}>
                    {(blocked) => (
                      <li>
                        <Id>{blocked.backend}</Id>: <Theirs>{blocked.reason}</Theirs>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            </Fact>
            <Fact label={w.derivedWith}>
              <Maybe value={summary().derived_with}>{(derived) => <>{count(derived.kb_release)}</>}</Maybe>
            </Fact>
          </Facts>
        )}
      </Show>
    </Group>
  );
}

function Profile(props: { machine: MachineProfile; hardwareClass: Outcome<HardwareClass> | undefined; classServed: boolean }): JSX.Element {
  const machine = (): MachineProfile => props.machine;
  return (
    <>
      <Facts>
        <Fact label={w.captured}>
          <Moment at={machine().captured_at} />
        </Fact>
        <Fact label={w.depth}>
          <Term name="ProbeDepth" word={machine().depth} />
        </Fact>
      </Facts>

      <Show when={props.classServed} fallback={<SummaryShown summary={machine().summary} />}>
        <Group heading={w.classHeading}>
          <p class="quiet">{w.classIntro}</p>
          <Shown
            outcome={props.hardwareClass}
            empty={(refusal) => (refusal.code === 'kb_not_synced' ? w.classNeedsKnowledge : undefined)}
          >
            {(one) => <ClassShown one={one} />}
          </Shown>
        </Group>
      </Show>

      <Group heading={w.system}>
        <Facts>
          <Fact label={w.system}>
            <Term name="OsFamily" word={machine().os.family} />
          </Fact>
          <Fact label={w.systemVersion}>
            <Maybe value={machine().os.distro ?? machine().os.version}>
              {(first) => (
                <>
                  <Value>
                    {[first, machine().os.distro === null ? null : machine().os.distro_version]
                      .filter((part) => part !== null)
                      .join(' ')}
                  </Value>
                  <Show when={machine().os.build}>
                    {(build) => (
                      <>
                        {', '}
                        {w.build} <Value>{build()}</Value>
                      </>
                    )}
                  </Show>
                </>
              )}
            </Maybe>
          </Fact>
          <Fact label={w.architecture}>
            <Value>{machine().os.arch}</Value>
          </Fact>
        </Facts>
      </Group>

      <Group heading={w.processor}>
        <Facts>
          <Fact label={w.processor}>
            <Maybe value={machine().cpu.model} />
          </Fact>
          <Fact label={w.cores}>
            <ul class="plain">
              <li>
                <Maybe value={machine().cpu.cores.physical}>{(n) => <>{count(n)}</>}</Maybe> {w.physicalCores}
              </li>
              <li>
                {count(machine().cpu.cores.logical)} {w.logicalCores}
              </li>
              <Show when={machine().cpu.cores.efficiency !== null && machine().cpu.cores.performance !== null}>
                <li>
                  {count(machine().cpu.cores.performance ?? 0)} {w.performanceCores}
                </li>
                <li>
                  {count(machine().cpu.cores.efficiency ?? 0)} {w.efficiencyCores}
                </li>
              </Show>
            </ul>
          </Fact>
        </Facts>
      </Group>

      <Group heading={w.memory}>
        <Facts>
          <Fact label={w.memoryTotal}>
            <Size bytes={machine().memory.total_bytes} />
          </Fact>
          <Fact label={w.memoryAvailable}>
            <Size bytes={machine().memory.available_bytes} />
          </Fact>
          <Fact label={w.memoryKind}>
            <Term name="MemoryKind" word={machine().memory.kind} />
          </Fact>
          <Fact label={w.memoryModules}>
            <Maybe value={machine().memory.modules}>{(n) => <>{count(n)}</>}</Maybe>
          </Fact>
        </Facts>
      </Group>

      <Group heading={w.graphics}>
        <Show when={machine().gpus.length > 0} fallback={<p>{w.noGraphics}</p>}>
          <ul class="cards">
            <For each={machine().gpus}>
              {(gpu) => (
                <li>
                  <Heading under={1}>
                    <Maybe value={gpu.name} />
                  </Heading>
                  <Facts>
                    <Fact label={w.vendor}>
                      <Value>{gpu.vendor}</Value>
                    </Fact>
                    <Fact label={w.kind}>
                      <Term name="GpuKind" word={gpu.kind} />
                    </Fact>
                    <Fact label={w.dedicatedMemory}>
                      <Size bytes={gpu.vram_total_bytes} />
                    </Fact>
                    <Fact label={w.dedicatedFree}>
                      <Size bytes={gpu.vram_free_bytes} />
                    </Fact>
                    <Fact label={w.sharedMemory}>
                      <Size bytes={gpu.shared_memory_bytes} />
                    </Fact>
                    <Fact label={w.driver}>
                      <Maybe value={gpu.driver.version} />
                    </Fact>
                  </Facts>
                </li>
              )}
            </For>
          </ul>
        </Show>
        <Show when={machine().ignored_adapters.length > 0}>
          <Heading under={1}>{w.ignored}</Heading>
          <ul>
            <For each={machine().ignored_adapters}>
              {(adapter) => (
                <li>
                  <Value>{adapter.name}</Value>: <Term name="IgnoredReason" word={adapter.reason} />
                </li>
              )}
            </For>
          </ul>
        </Show>
      </Group>

      <Group heading={w.storage}>
        <ul class="cards">
          <For each={machine().storage}>
            {(volume) => (
              <li>
                <Heading under={1}>
                  <Id>{volume.mount}</Id>
                </Heading>
                <Facts>
                  <Fact label={w.free}>
                    <Size bytes={volume.free_bytes} /> {w.of} <Size bytes={volume.total_bytes} />
                  </Fact>
                  <Fact label={w.media}>
                    <Term name="StorageMedia" word={volume.media} />
                  </Fact>
                  <Fact label={w.holds}>
                    <Show when={volume.holds.length > 0} fallback={common.none}>
                      <ul class="plain">
                        <For each={volume.holds}>
                          {(role) => (
                            <li>
                              <Term name="StorageRole" word={role} />
                            </li>
                          )}
                        </For>
                      </ul>
                    </Show>
                  </Fact>
                </Facts>
              </li>
            )}
          </For>
        </ul>
      </Group>

      <Group heading={w.power}>
        <Facts>
          <Fact label={w.formFactor}>
            <Term name="FormFactor" word={machine().power.form_factor} />
          </Fact>
          <Fact label={w.mains}>
            <YesNo value={machine().power.ac_online} />
          </Fact>
          <Fact label={w.battery}>
            <Show when={machine().power.battery_present !== false} fallback={w.noBattery}>
              <Maybe value={machine().power.battery_percent}>
                {(percent) => (
                  <>
                    {figure(percent)} {w.batteryPercent}
                  </>
                )}
              </Maybe>
            </Show>
          </Fact>
        </Facts>
      </Group>

      <Group heading={w.warnings}>
        <Show when={machine().warnings.length > 0} fallback={<p>{w.noWarnings}</p>}>
          <ul>
            <For each={machine().warnings}>
              {(warning) => (
                <li>
                  <Id>{warning.code}</Id>
                  <Show when={warning.detail}>
                    {': '}
                    <Theirs>{warning.detail}</Theirs>
                  </Show>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </Group>

      <Group heading={w.engines}>
        <Show when={machine().engines.length > 0} fallback={<p>{w.noEngines}</p>}>
          <ul class="cards">
            <For each={machine().engines}>
              {(engine) => (
                <li>
                  <Heading under={1}>
                    <Value>{engine.label ?? engine.id}</Value>
                  </Heading>
                  <Facts>
                    <Fact label={w.installed}>
                      <YesNo value={engine.installed} />
                    </Fact>
                    <Fact label={w.running}>
                      <Show when={engine.running !== null} fallback={w.notChecked}>
                        <YesNo value={engine.running} />
                      </Show>
                    </Fact>
                  </Facts>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </Group>

      <Group heading={w.stores}>
        <Show when={machine().model_stores.length > 0} fallback={<p>{w.noStores}</p>}>
          <ul class="cards">
            <For each={machine().model_stores}>
              {(store) => (
                <li>
                  <Heading under={1}>
                    <Value>{store.label ?? store.kind}</Value>
                  </Heading>
                  <Facts>
                    <Fact label={w.exists}>
                      <YesNo value={store.exists} />
                    </Fact>
                    <Fact label={w.readable}>
                      <YesNo value={store.readable} />
                    </Fact>
                    <Fact label={w.models}>{count(store.models.length)}</Fact>
                  </Facts>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </Group>

      <details>
        <summary>{w.unknown({ n: count(machine().unknown.length) })}</summary>
        <p>{w.unknownIntro}</p>
        <ul>
          <For each={machine().unknown}>
            {(fact) => (
              <li>
                <Id>{fact.fact}</Id>: <Term name="UnknownReason" word={fact.reason} />
              </li>
            )}
          </For>
        </ul>
      </details>
    </>
  );
}

export function MachineSection(props: {
  machine: Outcome<MachineProfile> | undefined;
  /** The class, from its own resource. Left out where the server does not serve one. */
  hardwareClass?: Outcome<HardwareClass> | undefined;
  /** Whether this server serves the class as a resource of its own. */
  classServed?: boolean | undefined;
}): JSX.Element {
  return (
    <Section id="machine" heading={w.heading}>
      <Shown outcome={props.machine}>
        {(machine) => <Profile machine={machine} hardwareClass={props.hardwareClass} classServed={props.classServed === true} />}
      </Shown>
    </Section>
  );
}
