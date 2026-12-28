// SPDX-License-Identifier: Apache-2.0
// Overview (spec F14, D-F14-10): Fire's state in the server's words, its version and channel and
// where its knowledge base stands; the endpoint with each model it serves; the alerts the server
// raises, each opening the place it is dealt with where the table of D-F14-10 says so.

import { createResource, For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { EndpointStatus, ServedCapability } from '../../shared/api/fire-v1.gen';
import { count } from '../../shared/format';
import { Fact, Facts, Id, Maybe, Shown, Term, Value, YesNo } from '../../shared/ui/pieces';
import { CopyButton } from '../../setup/cards/Ready';
import { SpeedShown } from '../../setup/sections/Candidate';
import { BenchFigures } from '../../setup/sections/Measured';
import { Group, Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { alertsOf } from '../Dashboard';
import { AlertShown, type Place } from '../parts/Alert';
import { readable, Served } from '../parts/Served';

function Serving(props: { endpoint: EndpointStatus }): JSX.Element {
  const w = words.overview;
  let address: HTMLElement | undefined;
  return (
    <>
      <Facts>
        <Fact label={w.baseUrl}>
          <code ref={(element) => (address = element)}>{props.endpoint.base_url}</code>{' '}
          <CopyButton text={props.endpoint.base_url} label={w.copy} target={() => address} />
        </Fact>
      </Facts>
      <Show when={props.endpoint.models.length > 0} fallback={<p>{w.noModels}</p>}>
        <ul class="cards">
          <For each={props.endpoint.models}>
            {(model) => (
              <li>
                <Facts>
                  <Fact label={w.model}>
                    <Value>{model.model}</Value>
                  </Fact>
                  <Fact label={w.slot}>
                    <Term name="Slot" word={model.slot} />
                  </Fact>
                  <Fact label={w.resident}>
                    <YesNo value={model.resident} />
                  </Fact>
                  <Fact label={w.serving}>
                    <YesNo value={model.serving} />
                  </Fact>
                  <Show when={!model.serving}>
                    <Fact label={w.reason}>
                      <Maybe value={model.reason}>{(reason) => <Id>{reason}</Id>}</Maybe>
                    </Fact>
                  </Show>
                </Facts>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </>
  );
}

/** One model as this machine serves it: its measured figure, then the plan's estimate beside it (D-F14-10). */
function ModelServed(props: { one: ServedCapability }): JSX.Element {
  const w = words.overview;
  return (
    <li>
      <Facts>
        <Fact label={w.model}>
          <Value>{props.one.model}</Value>
        </Fact>
        <Fact label={w.slot}>
          <Term name="Slot" word={props.one.slot} />
        </Fact>
        <Fact label={w.context}>
          <Maybe value={props.one.context}>{(context) => <>{w.tokens(count(context))}</>}</Maybe>
        </Fact>
        <Fact label={w.residency}>
          <Term name="ResidencyMode" word={props.one.residency} />
        </Fact>
        <Fact label={w.serving}>
          <YesNo value={props.one.serving} />
        </Fact>
        <Show when={!props.one.serving}>
          <Fact label={w.reason}>
            <Maybe value={props.one.reason}>{(reason) => <Id>{reason}</Id>}</Maybe>
          </Fact>
        </Show>
      </Facts>
      <Group heading={w.measured}>
        <Show when={props.one.measured} fallback={<p>{w.notMeasured}</p>}>
          {(measured) => <BenchFigures records={[measured().record]} />}
        </Show>
      </Group>
      <Group heading={w.estimate}>
        <Show when={props.one.estimate} fallback={<p>{w.noEstimate}</p>}>
          {(estimate) => <SpeedShown speed={estimate()} />}
        </Show>
      </Group>
    </li>
  );
}

export function OverviewPage(): JSX.Element {
  const board = useBoard();
  const w = words.overview;
  const [kb] = createResource(
    () => readable(board.fire.serves, 'kb', board.fire.reading),
    () => board.fire.read('/fire/v1/kb')
  );
  const [capabilities] = createResource(
    () => readable(board.fire.serves, 'capabilities', board.fire.reading),
    () => board.fire.read('/fire/v1/capabilities')
  );
  const place = (where: Place): void => {
    if ('area' in where) board.openSetup();
    else board.openPage(where.page);
  };
  return (
    <>
      <Section id="overview-fire" heading={w.fire}>
        <Shown outcome={board.status()}>
          {(status) => (
            <Facts>
              <Fact label={w.state}>
                <Term name="FireState" word={status.state} />
              </Fact>
              <Fact label={w.version}>
                <Value>{status.version}</Value>
              </Fact>
              <Fact label={w.channel}>
                <Term name="Channel" word={status.channel} />
              </Fact>
            </Facts>
          )}
        </Shown>
        <Served feature="kb">
          <Shown outcome={kb()}>
            {(document) => (
              <Facts>
                <Fact label={w.kbRelease}>
                  <Show when={document.release !== null} fallback={w.noRelease}>
                    <Value>{document.release}</Value>
                  </Show>
                </Fact>
                <Fact label={w.kbPosture}>
                  <Term name="KbPosture" word={document.posture} />
                </Fact>
              </Facts>
            )}
          </Shown>
        </Served>
      </Section>

      <Section id="overview-endpoint" heading={w.endpoint}>
        <Show when={board.document()}>
          {(status) => (
            <Show when={status().endpoint} fallback={<p>{w.noEndpoint}</p>}>
              {(endpoint) => <Serving endpoint={endpoint()} />}
            </Show>
          )}
        </Show>
      </Section>

      <Section id="overview-served" heading={w.served}>
        <Served feature="capabilities">
          <Shown outcome={capabilities()}>
            {(document) => (
              <Show when={document.models.length > 0} fallback={<p>{w.noModels}</p>}>
                <ul class="cards">
                  <For each={document.models}>{(one) => <ModelServed one={one} />}</For>
                </ul>
              </Show>
            )}
          </Shown>
        </Served>
      </Section>

      <Section id="overview-alerts" heading={w.alerts}>
        <Served feature="alerts">
          <Show when={alertsOf(board.document()).length > 0} fallback={<p>{w.noAlerts}</p>}>
            <For each={alertsOf(board.document())}>{(alert) => <AlertShown alert={alert} onPlace={place} />}</For>
          </Show>
        </Served>
      </Section>

      <p class="actions">
        <button type="button" onClick={() => board.openSetup()}>
          {w.planAgain}
        </button>
      </p>
    </>
  );
}
