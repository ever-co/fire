// SPDX-License-Identifier: Apache-2.0
// Services (spec F14, D-F14-12): each engine instance Fire supervises, with its state in the
// server's words, its process and port, the moment it entered that state, its restarts, its last
// exit, its confinement and the memory it claims (from the residency document, by its
// `service_id`). The acts and the log are drawn where the server names their features.

import { createEffect, createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { ExitReport, InstanceResidency, ServiceStatus, Services } from '../../shared/api/fire-v1.gen';
import { count } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Moment, Shown, Size, Term, Value } from '../../shared/ui/pieces';
import { Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { Offers } from '../parts/Offers';
import { readable, Served } from '../parts/Served';

const w = words.services;

function Exit(props: { exit: ExitReport }): JSX.Element {
  return (
    <>
      <Term name="EndedBy" word={props.exit.by} /> · {w.exitPhase} <Term name="ExitPhase" word={props.exit.phase} />
      <Show when={props.exit.code !== null && props.exit.code !== undefined}>
        {' '}
        · {w.exitCode} <Id>{props.exit.code}</Id>
      </Show>{' '}
      · {w.exitAt} <Moment at={props.exit.at} />
    </>
  );
}

function Claim(props: { instance: InstanceResidency | undefined }): JSX.Element {
  return (
    <Show when={props.instance?.claim} fallback={<span class="quiet">{w.noClaim}</span>}>
      {(claim) => (
        <ul class="plain">
          <For each={claim()}>
            {(one) => (
              <li>
                <Id>{one.device}</Id> <Term name="MemoryPool" word={one.pool} />: <Size bytes={one.bytes} />
              </li>
            )}
          </For>
        </ul>
      )}
    </Show>
  );
}

/** Which instances' logs the person has open, by `service_id`: the page's, not a card's (D-F14-40). */
interface OpenLogs {
  open: (service: string) => boolean;
  toggle: (service: string) => void;
  /** Counts the events that say an instance changed (`services`, `service_state`): an open log is read again at each. */
  changed: () => number;
}

/**
 * The newest lines of an instance's log, read only when asked and dropped when closed (D-F14-12, D-F14-21). A card
 * is drawn anew from every new document of the instances, so whether its log is open is kept by the page: an open
 * log stays open, and is read again, when Fire's events draw the list again (D-F14-40).
 */
function Log(props: { service: string; logs: OpenLogs }): JSX.Element {
  const board = useBoard();
  const open = (): boolean => props.logs.open(props.service);
  const [tail] = createResource(
    () => (open() ? `${props.service} ${board.fire.reading()} ${props.logs.changed()}` : false),
    () => board.fire.read('/fire/v1/services/{service_id}/logs', { service_id: props.service })
  );
  return (
    <>
      <p class="actions">
        <button type="button" aria-expanded={open()} onClick={() => props.logs.toggle(props.service)}>
          {open() ? w.hideLog : w.showLog}
        </button>
      </p>
      <Show when={open()}>
        <Shown outcome={tail()}>
          {(log) => (
            <>
              <Show when={log.truncated}>
                <p class="quiet">{w.logTruncated}</p>
              </Show>
              <Show when={log.lines.length > 0} fallback={<p>{w.logEmpty}</p>}>
                <pre class="log" translate="no">
                  {log.lines.join('\n')}
                </pre>
              </Show>
            </>
          )}
        </Shown>
      </Show>
    </>
  );
}

function Service(props: { service: ServiceStatus; residency: InstanceResidency | undefined; logs: OpenLogs }): JSX.Element {
  const board = useBoard();
  const one = (): ServiceStatus => props.service;
  const says = (sentence: string): JSX.Element => (
    <p>
      <Value>{one().model}</Value> · {sentence}
    </p>
  );
  const id = (): { service_id: string } => ({ service_id: one().service_id });
  return (
    <li>
      <Facts>
        <Fact label={w.instance}>
          <Id>{one().service_id}</Id>
        </Fact>
        <Fact label={w.model}>
          <Value>{one().model}</Value>
        </Fact>
        <Fact label={w.slot}>
          <Term name="Slot" word={one().slot} />
        </Fact>
        <Fact label={w.state}>
          <Term name="ServiceState" word={one().state} />
        </Fact>
        <Fact label={w.since}>
          <Moment at={one().since} />
        </Fact>
        <Fact label={w.pid}>
          <Maybe value={one().pid}>{(pid) => <Id>{pid}</Id>}</Maybe>
        </Fact>
        <Fact label={w.port}>
          <Maybe value={one().port}>{(port) => <Id>{port}</Id>}</Maybe>
        </Fact>
        <Fact label={w.restarts}>{count(one().restarts)}</Fact>
        <Fact label={w.lastExit}>
          <Show when={one().last_exit} fallback={<span class="quiet">{w.noExit}</span>}>
            {(exit) => <Exit exit={exit()} />}
          </Show>
        </Fact>
        <Fact label={w.confinement}>
          <Show when={one().confinement} fallback={<span class="quiet">{w.notConfined}</span>}>
            {(confinement) => (
              <>
                {w.writes} <Term name="Sandbox" word={confinement().writes} /> · {w.network} <Term name="Sandbox" word={confinement().network} />
                <For each={confinement().notes ?? []}>
                  {(note) => (
                    <>
                      {' '}
                      · <Term name="ConfineNote" word={note} />
                    </>
                  )}
                </For>
              </>
            )}
          </Show>
        </Fact>
        <Fact label={w.runsAs}>
          <Show
            when={one().account}
            fallback={<span class="quiet">{one().pid !== undefined || one().confinement ? w.ownAccount : w.notRunning}</span>}
          >
            {(account) => <Value>{account()}</Value>}
          </Show>
        </Fact>
        <Fact label={w.claim}>
          <Claim instance={props.residency} />
        </Fact>
        <Fact label={w.upstream}>
          <Term name="UpstreamAuth" word={one().upstream_auth} />
        </Fact>
      </Facts>
      <Show when={board.fire.serves('services_write') === true}>
        <Offers
          offers={one().offers}
          acts={{
            start: { send: () => board.fire.send('/fire/v1/services/{service_id}/start', id(), null) },
            stop: { confirm: { heading: words.acts.stop, says: says(w.stopSays) }, send: () => board.fire.send('/fire/v1/services/{service_id}/stop', id(), null) },
            restart: {
              confirm: { heading: words.acts.restart, says: says(w.restartSays) },
              send: () => board.fire.send('/fire/v1/services/{service_id}/restart', id(), null)
            }
          }}
        />
      </Show>
      <Show when={board.fire.serves('service_logs') === true}>
        <Log service={one().service_id} logs={props.logs} />
      </Show>
    </li>
  );
}

export function ServicesPage(): JSX.Element {
  const board = useBoard();
  // Read when the page opens and when the person reads again; read again when a run's event says a
  // service changed state; drawn from a `services` event's own data where the server sends one (D-F14-7).
  const [changed, setChanged] = createSignal(0);
  const [read] = createResource(
    () => (board.fire.serves('services') === true ? `${board.fire.reading()} ${changed()}` : false),
    () => board.fire.read('/fire/v1/services')
  );
  const [shown, setShown] = createSignal<Outcome<Services>>();
  createEffect(() => {
    const outcome = read();
    if (outcome !== undefined) setShown(outcome);
  });
  board.on('services', (event) => {
    try {
      const document = JSON.parse(event.data) as Services;
      if (Array.isArray(document.services)) setShown({ kind: 'document', document });
    } catch {
      setChanged((n) => n + 1);
    }
  });
  board.on('service_state', () => {
    if (board.fire.serves('status_events') !== true) setChanged((n) => n + 1);
  });
  // What an instance holds is read again whenever an event says an instance changed (D-F14-7).
  const [held, setHeld] = createSignal(0);
  board.on('services', () => setHeld((n) => n + 1));
  board.on('service_state', () => setHeld((n) => n + 1));
  const [residency] = createResource(
    () => {
      const reading = readable(board.fire.serves, 'residency', board.fire.reading);
      return reading === false ? false : `${String(reading)} ${String(held())}`;
    },
    () => board.fire.read('/fire/v1/residency')
  );
  const [openLogs, setOpenLogs] = createSignal<ReadonlySet<string>>(new Set());
  const logs: OpenLogs = {
    changed: held,
    open: (service) => openLogs().has(service),
    toggle: (service) =>
      setOpenLogs((now) => {
        const next = new Set(now);
        if (!next.delete(service)) next.add(service);
        return next;
      })
  };
  const claimOf = (service: string): InstanceResidency | undefined => {
    const outcome = residency();
    return outcome?.kind === 'document' ? outcome.document.instances.find((one) => one.service_id === service) : undefined;
  };
  return (
    <Section id="services" heading={w.heading} intro={w.intro}>
      <Served feature="services">
        <Shown outcome={shown()}>
          {(document) => (
            <Show when={document.services.length > 0} fallback={<p>{w.none}</p>}>
              <ul class="cards">
                <For each={document.services}>{(service) => <Service service={service} residency={claimOf(service.service_id)} logs={logs} />}</For>
              </ul>
            </Show>
          )}
        </Shown>
      </Served>
      <Served feature="services_write">{null}</Served>
      <Served feature="service_logs">{null}</Served>
    </Section>
  );
}
