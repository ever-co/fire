// SPDX-License-Identifier: Apache-2.0
// Connect (spec F14, D-F14-17): the base address, the models, the ready-made commands and the keys,
// drawn by the setup view's own endpoint card (D-F13-43: a key made here is shown once, held in that
// card's memory and nowhere else), with "Revoke" where the key list offers it; and the endpoint's
// two settings, each with the sentence of what it allows and what it never allows, changed through
// the settings route where the document marks them writable. The page names no client application
// (Q-F14-4).

import { createResource, For, Show, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';
import type { KeyShown, Settings } from '../../shared/api/fire-v1.gen';
import { Shown, Theirs, Value } from '../../shared/ui/pieces';
import { SentShown } from '../../setup/cards/Sent';
import { ReadyCard } from '../../setup/cards/Ready';
import { command } from '../../setup/fire';
import { Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { Confirm } from '../parts/Confirm';
import { Offers } from '../parts/Offers';
import { readable, Served } from '../parts/Served';

const w = words.connect;

/** Access without a key (`AR-F11-F14-1`): turning it on is confirmed, turning it off is not. */
function Keyless(props: { settings: Settings }): JSX.Element {
  const board = useBoard();
  const sending = command<unknown>();
  const on = (): boolean => props.settings.keyless_loopback.value;
  const set = (value: boolean): void => void sending.run(() => board.fire.send('/fire/v1/settings', {}, { keyless_loopback: value }));
  const writable = (): boolean => props.settings.keyless_loopback.writable && board.fire.serves('settings_write') === true;
  return (
    <>
      <p>{w.keylessSays}</p>
      <p class="lead">{on() ? w.keylessOn : w.keylessOff}</p>
      <Show when={writable()} fallback={<p class="quiet">{w.notWritable}</p>}>
        <p class="actions">
          <Show
            when={on()}
            fallback={
              <Confirm trigger={w.turnOn} heading={w.keyless} confirm={w.turnOn} onConfirm={() => set(true)} disabled={sending.state().kind === 'sending'}>
                <p>{w.keylessConfirm}</p>
              </Confirm>
            }
          >
            <button type="button" disabled={sending.state().kind === 'sending'} onClick={() => set(false)}>
              {w.turnOff}
            </button>
          </Show>
        </p>
      </Show>
      <SentShown state={sending.state()} asked={null} />
    </>
  );
}

/** The web pages allowed to call the endpoint (`AR-F11-F14-2`), each as written. */
function Origins(props: { settings: Settings }): JSX.Element {
  return (
    <>
      <p>{w.originsSays}</p>
      <Show when={props.settings.cors_origins.value.length > 0} fallback={<p class="quiet">{w.noOrigins}</p>}>
        <ul class="plain">
          <For each={props.settings.cors_origins.value}>
            {(origin) => (
              <li>
                <Value>{origin}</Value>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <Show when={!props.settings.cors_origins.writable}>
        <p class="quiet">{w.notWritable}</p>
      </Show>
    </>
  );
}

export function ConnectPage(): JSX.Element {
  const board = useBoard();
  const [settings] = createResource(
    () => readable(board.fire.serves, 'settings', board.fire.reading),
    () => board.fire.read('/fire/v1/settings')
  );
  return (
    <>
      <ReadyCard
        endpoint={board.document()?.endpoint}
        keyActs={(key: KeyShown) => (
          <Offers
            offers={key.offers}
            acts={{
              revoke: {
                confirm: {
                  heading: words.acts.revoke,
                  says: (
                    <p>
                      <Theirs>{key.name}</Theirs> · {w.revokeSays}
                    </p>
                  )
                },
                send: () => board.fire.send('/fire/v1/keys/{key_id}/revoke', { key_id: key.key_id }, null)
              }
            }}
          />
        )}
      />
      <Section id="connect-keyless" heading={w.keyless}>
        <Served feature="settings">
          <Shown outcome={settings()}>{(document) => <Keyless settings={document} />}</Shown>
        </Served>
      </Section>
      <Section id="connect-origins" heading={w.origins}>
        <Served feature="settings">
          <Shown outcome={settings()}>{(document) => <Origins settings={document} />}</Shown>
        </Served>
      </Section>
    </>
  );
}
