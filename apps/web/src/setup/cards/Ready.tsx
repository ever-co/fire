// SPDX-License-Identifier: Apache-2.0
// Step 9, ready: the endpoint card (spec F13, D-F13-43). The base address, each model served with
// whether it is serving and the reason when it is not, and the ready-made commands of
// `endpoint.examples`, each copied with one button. "Make a key" sends the name the person gave; the
// key's text is shown once, held in this card's memory and nowhere else, and put in place of
// `<key>` in the commands — the only change the page makes to them. Without one, the commands keep
// `<key>` and the card lists the keys there are, by name and date only.

import { createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import { idempotencyKey } from '../../shared/api/command';
import type { EndpointStatus, KeyShown, NewKey } from '../../shared/api/fire-v1.gen';
import { Id, Moment, Prose, Shown, Term, Theirs, YesNo } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { Group, Heading, Section } from '../sections/Section';
import { SentShown } from './Sent';

/** The placeholder F12 D-F12-67 puts where a key goes. */
const PLACEHOLDER = '<key>';

/**
 * Copies a command, through the platform's clipboard (the page's origin is loopback, which browsers
 * treat as secure), and says what happened (D-F13-84): the text is selected on the page first, so a
 * browser that refuses — or has no clipboard to offer — leaves it ready to be copied by hand.
 */
export function CopyButton(props: { text: string; label: string; target: () => HTMLElement | undefined }): JSX.Element {
  const [said, setSaid] = createSignal<'copied' | 'refused'>();
  const copy = (): void => {
    setSaid(undefined);
    const target = props.target();
    const selection = typeof window.getSelection === 'function' ? window.getSelection() : null;
    if (target !== undefined && selection !== null) selection.selectAllChildren(target);
    const clipboard = typeof navigator === 'undefined' ? undefined : navigator.clipboard;
    if (clipboard === undefined || typeof clipboard.writeText !== 'function') {
      setSaid('refused');
      return;
    }
    clipboard.writeText(props.text).then(
      () => setSaid('copied'),
      () => setSaid('refused')
    );
  };
  return (
    <>
      <button type="button" onClick={copy}>
        {props.label}
      </button>
      <span class="quiet" role="status">
        {said() === 'copied' ? words.readyCard.copied : said() === 'refused' ? words.readyCard.copyRefused : ''}
      </span>
    </>
  );
}

export function ReadyCard(props: {
  endpoint: EndpointStatus | null | undefined;
  /** What a key may have done to it, drawn after it: the dashboard's revoke (spec F14, D-F14-17). */
  keyActs?: ((key: KeyShown) => JSX.Element) | undefined;
}): JSX.Element {
  const fire = useFire();
  const w = words.readyCard;
  const [name, setName] = createSignal<string>(w.keyName);
  const [made, setMade] = createSignal<NewKey>();
  const [pending, setPending] = createSignal<string>();
  const making = command<NewKey>();
  const [keys] = createResource(
    () => (fire.serves('keys') === true ? { reading: fire.reading(), made: made()?.key_id } : false),
    () => fire.read('/fire/v1/keys')
  );
  const withKey = (text: string): string => {
    const key = made()?.key;
    return key === undefined ? text : text.split(PLACEHOLDER).join(key);
  };
  const make = (): void => {
    const key = pending() ?? idempotencyKey();
    setPending(key);
    void making.run(() => fire.send('/fire/v1/keys', {}, { name: name() }, { idempotencyKey: key })).then((outcome) => {
      if (outcome.kind !== 'unreachable') setPending(undefined);
      if (outcome.kind === 'document') setMade(outcome.document);
    });
  };
  return (
    <Section id="ready" heading={w.heading}>
      <Show when={props.endpoint} fallback={<p>{w.noEndpoint}</p>}>
        {(endpoint) => (
          <>
            <p>
              {w.base} <Id>{endpoint().base_url}</Id>
            </p>
            <ul class="cards">
              <For each={endpoint().models}>
                {(model) => (
                  <li>
                    <Heading>
                      <Id>{model.model}</Id>
                    </Heading>
                    <p>
                      {w.serving} <YesNo value={model.serving} />
                    </p>
                    <Show when={!model.serving && model.reason}>
                      {(reason) => (
                        <p>
                          <Theirs>{reason()}</Theirs>
                        </p>
                      )}
                    </Show>
                  </li>
                )}
              </For>
            </ul>
            <Group heading={w.commandsHeading}>
              <Show when={(endpoint().examples ?? []).length > 0} fallback={<p class="quiet">{w.noCommands}</p>}>
                <ul class="plain">
                  <For each={endpoint().examples}>
                    {(example) => {
                      let shown: HTMLPreElement | undefined;
                      return (
                        <li>
                          <p>
                            <Id>{example.model}</Id>, <Term name="Shell" word={example.shell} />
                          </p>
                          <pre ref={(element) => (shown = element)}>{withKey(example.command)}</pre>
                          <p class="actions">
                            <CopyButton text={withKey(example.command)} label={w.copy} target={() => shown} />
                          </p>
                        </li>
                      );
                    }}
                  </For>
                </ul>
                <Show when={made() === undefined}>
                  <p class="quiet">
                    <Prose text={w.placeholder} />
                  </p>
                </Show>
              </Show>
            </Group>
          </>
        )}
      </Show>

      <Show when={fire.serves('keys') === true}>
        <Group heading={w.keysHeading}>
          <Show
            when={made()}
            fallback={
              <form onSubmit={(event) => event.preventDefault()}>
                <p class="field">
                  <label for="key-name">{w.keyNameLabel}</label>
                  <input id="key-name" type="text" value={name()} maxLength={64} onInput={(event) => setName(event.currentTarget.value)} />
                </p>
                <p class="actions">
                  <button type="button" disabled={name().trim() === '' || making.state().kind === 'sending'} onClick={make}>
                    {w.makeKey}
                  </button>
                </p>
              </form>
            }
          >
            {(key) => {
              let shown: HTMLPreElement | undefined;
              return (
                <div class="notice" data-kind="key">
                  <p class="lead">{w.keyOnce}</p>
                  <pre class="key" translate="no" ref={(element) => (shown = element)}>
                    {key().key}
                  </pre>
                  <p class="actions">
                    <CopyButton text={key().key} label={w.copyKey} target={() => shown} />
                  </p>
                </div>
              );
            }}
          </Show>
          <SentShown state={making.state()} asked={w.keyMade} />
          <Shown outcome={keys()}>
            {(list) => (
              <Show when={list.keys.length > 0} fallback={<p class="quiet">{w.noKeys}</p>}>
                <ul class="plain">
                  <For each={list.keys}>
                    {(one) => (
                      <li>
                        <Theirs>{one.name}</Theirs>, <Moment at={one.created} />
                        <Show when={one.revoked}>
                          {(revoked) => (
                            <>
                              {', '}
                              {w.revoked} <Moment at={revoked()} />
                            </>
                          )}
                        </Show>
                        {props.keyActs?.(one)}
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            )}
          </Shown>
        </Group>
      </Show>
    </Section>
  );
}
