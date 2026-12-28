// SPDX-License-Identifier: Apache-2.0
// Models (spec F14, D-F14-11): what is served now — each device's budget and what is held there,
// each model's instance with its residency, state, claim and use — in the residency document's
// order; the store, where the server serves it; and the model catalogue of the release in use,
// drawn by the setup view's own component.

import { createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { InstanceResidency, ResidencyView, StoreInventory } from '../../shared/api/fire-v1.gen';
import { count } from '../../shared/format';
import { Fact, Facts, Id, Moment, Shown, Size, Term, Value } from '../../shared/ui/pieces';
import { CatalogueSection } from '../../setup/sections/Catalogue';
import { Group, Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { Offers } from '../parts/Offers';
import { readable, Served } from '../parts/Served';

const w = words.models;

/** An instance with the acts the server offers on it, once it says them (`AR-F12-F14-6`). */
type Offered = InstanceResidency & { offers?: string[] };

function Instance(props: { instance: Offered }): JSX.Element {
  const board = useBoard();
  const one = (): Offered => props.instance;
  return (
    <li>
      <Facts>
        <Fact label={words.services.model}>
          <Value>{one().model}</Value>
        </Fact>
        <Fact label={words.services.slot}>
          <Term name="Slot" word={one().slot} />
        </Fact>
        <Fact label={w.residency}>
          <Term name="ResidencyMode" word={one().residency} />
        </Fact>
        <Fact label={words.services.state}>
          <Term name="ServiceState" word={one().state} />
        </Fact>
        <Fact label={words.services.claim}>
          <Show when={one().claim} fallback={<span class="quiet">{words.services.noClaim}</span>}>
            {(claim) => (
              <ul class="plain">
                <For each={claim()}>
                  {(held) => (
                    <li>
                      <Id>{held.device}</Id>: <Size bytes={held.bytes} />
                    </li>
                  )}
                </For>
              </ul>
            )}
          </Show>
        </Fact>
        <Fact label={w.inFlight}>{count(one().in_flight)}</Fact>
        <Fact label={w.lastUsed}>
          <Show when={one().last_used} fallback={<span class="quiet">{w.neverUsed}</span>}>
            {(at) => <Moment at={at()} />}
          </Show>
        </Fact>
        <Show when={one().idle_since}>
          {(at) => (
            <Fact label={w.idleSince}>
              <Moment at={at()} />
            </Fact>
          )}
        </Show>
        <Show when={one().load_refused}>
          {(reason) => (
            <Fact label={w.loadRefused}>
              <Term name="RefusalReason" word={reason()} />
            </Fact>
          )}
        </Show>
        <Show when={one().unloaded}>
          {(unloaded) => (
            <Fact label={w.unloaded}>
              <Moment at={unloaded().at} /> · <Term name="UnloadCause" word={unloaded().cause} />
            </Fact>
          )}
        </Show>
      </Facts>
      <Offers
        offers={one().offers}
        acts={{
          load: { send: () => board.fire.send('/fire/v1/models/{model}/load', { model: one().model }, null) },
          unload: {
            confirm: {
              heading: words.acts.unload,
              says: (
                <p>
                  <Value>{one().model}</Value> · {w.unloadSays}
                </p>
              )
            },
            send: () => board.fire.send('/fire/v1/models/{model}/unload', { model: one().model }, null)
          }
        }}
      />
    </li>
  );
}

function Ledger(props: { view: ResidencyView }): JSX.Element {
  return (
    <>
      <Group heading={w.devices}>
        <Show when={props.view.devices.length > 0} fallback={<p>{w.noDevices}</p>}>
          <ul class="cards">
            <For each={props.view.devices}>
              {(device) => (
                <li>
                  <Facts>
                    <Fact label={w.device}>
                      <Id>{device.device}</Id>
                    </Fact>
                    <Fact label={w.budget}>
                      <Size bytes={device.budget_bytes} />
                    </Fact>
                    <Fact label={w.held}>
                      <Size bytes={device.held_bytes} />
                    </Fact>
                    <Fact label={w.freeNow}>
                      <Size bytes={device.free_now_bytes} />
                    </Fact>
                  </Facts>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </Group>
      <Group heading={w.instances}>
        <Show when={props.view.instances.length > 0} fallback={<p>{w.noInstances}</p>}>
          <ul class="cards">
            <For each={props.view.instances}>{(instance) => <Instance instance={instance} />}</For>
          </ul>
        </Show>
      </Group>
    </>
  );
}

/** What the store keeps, file by file, with its total as the document states it (D-F14-11). */
function Store(props: { store: StoreInventory }): JSX.Element {
  return (
    <>
      <Facts>
        <Fact label={w.storeTotal}>
          <Size bytes={props.store.total_bytes} />
        </Fact>
      </Facts>
      <Show when={props.store.files.length > 0} fallback={<p>{w.storeEmpty}</p>}>
        <ul class="cards">
          <For each={props.store.files}>
            {(file) => (
              <li>
                <Facts>
                  <Fact label={w.artifacts}>
                    <Value>{file.artifacts.join(', ')}</Value>
                  </Fact>
                  <Fact label={w.bytes}>
                    <Size bytes={file.bytes} />
                  </Fact>
                  <Fact label={w.source}>
                    <Term name="ArtifactSource" word={file.source} />
                  </Fact>
                  <Fact label={w.servedBy}>
                    <Show when={file.served_by.length > 0} fallback={<span class="quiet">{w.servedByNone}</span>}>
                      <Value>{file.served_by.join(', ')}</Value>
                    </Show>
                  </Fact>
                  <Fact label={w.keptBy}>
                    <Show when={file.kept_by.length > 0} fallback={<span class="quiet">{w.keptByNone}</span>}>
                      <For each={file.kept_by}>
                        {(run) => (
                          <>
                            <Id>{run}</Id>{' '}
                          </>
                        )}
                      </For>
                    </Show>
                  </Fact>
                </Facts>
              </li>
            )}
          </For>
        </ul>
        <p class="quiet">{w.removeByUndo}</p>
      </Show>
    </>
  );
}

export function ModelsPage(): JSX.Element {
  const board = useBoard();
  // What each model holds follows its engine instance: read again when an event says an instance changed (D-F14-7).
  const [changed, setChanged] = createSignal(0);
  board.on('services', () => setChanged((n) => n + 1));
  board.on('service_state', () => setChanged((n) => n + 1));
  const [residency] = createResource(
    () => {
      const reading = readable(board.fire.serves, 'residency', board.fire.reading);
      return reading === false ? false : `${String(reading)} ${String(changed())}`;
    },
    () => board.fire.read('/fire/v1/residency')
  );
  const [store] = createResource(
    () => readable(board.fire.serves, 'models', board.fire.reading),
    () => board.fire.read('/fire/v1/models')
  );
  const [catalogue] = createResource(
    () => readable(board.fire.serves, 'catalog', board.fire.reading),
    () => board.fire.read('/fire/v1/catalog')
  );
  return (
    <>
      <Section id="models-served" heading={w.servedNow}>
        <Served feature="residency">
          <Shown outcome={residency()} none={(refusal) => (refusal.code === 'not_found' ? w.noInstances : undefined)}>
            {(view) => <Ledger view={view} />}
          </Shown>
        </Served>
      </Section>
      <Section id="models-store" heading={w.store}>
        <Served feature="models">
          <Shown outcome={store()}>{(document) => <Store store={document} />}</Shown>
        </Served>
      </Section>
      <Served feature="catalog">
        <CatalogueSection catalogue={catalogue()} />
      </Served>
    </>
  );
}
