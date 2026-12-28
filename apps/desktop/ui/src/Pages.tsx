// SPDX-License-Identifier: Apache-2.0
// The shell's own pages (spec F16, D-F16-22): Not set up, Stopped, Not answering, Problem and
// About — the states with no page of Fire's to show. Each says what the person can do, and the
// `fire` command it stands for, so that a person at a terminal can do the same.

import { For, Match, Show, Switch, type JSX } from 'solid-js';

import { words } from './i18n/en-GB';
import { Live } from './Live';
import { ask, type FireSaid, type Shown } from './shell';

/** A sentence with `code` marked: the commands are drawn as code. Text only, never markup. */
function Prose(props: { text: string }): JSX.Element {
  return (
    <For each={props.text.split('`')}>{(part, index) => (index() % 2 === 1 ? <code>{part}</code> : <>{part}</>)}</For>
  );
}

function Command(props: { text: string }): JSX.Element {
  return (
    <p class="quiet">
      {words.fireCommand} <Prose text={props.text} />
    </p>
  );
}

function Said(props: { fire: FireSaid }): JSX.Element {
  return (
    <div class="notice">
      <p>
        {words.fireSaid} <q lang="en">{props.fire.message}</q>
      </p>
      <p class="codes">
        {words.code} <code>{props.fire.code}</code>, {words.exitCode} <code>{props.fire.exit_code}</code>
        <Show when={props.fire.reason}>{(reason) => <> (<code>{reason()}</code>)</>}</Show>
      </p>
    </div>
  );
}

function Button(props: { label: string; command: Parameters<typeof ask>[0]; primary?: boolean }): JSX.Element {
  return (
    <button type="button" class={props.primary === true ? 'primary' : undefined} onClick={() => void ask(props.command)}>
      {props.label}
    </button>
  );
}

const problems: Readonly<Record<string, string>> = words.problem.states;

export function Page(props: { shown: Shown | undefined }): JSX.Element {
  return (
    <main>
      <p class="product">{words.product}</p>
      <Switch fallback={<p role="status">{words.waiting}</p>}>
        <Match when={props.shown?.page === 'live'}><Live /></Match>
        <Match when={props.shown?.page === 'not-set-up'}>
          <h1>{words.notSetUp.heading}</h1>
          <p>{words.notSetUp.says}</p>
          <p>{words.notSetUp.does}</p>
          <p class="actions">
            <Button label={words.notSetUp.button} command="set_up_fire" primary />
            <Button label={words.openInBrowser} command="open_in_browser" />
          </p>
          <Command text={words.notSetUp.command} />
        </Match>
        <Match when={props.shown?.page === 'stopped'}>
          <h1>{words.stopped.heading}</h1>
          <p>{words.stopped.says}</p>
          <p class="actions">
            <Button label={words.stopped.button} command="start_fire" primary />
          </p>
          <Command text={words.stopped.command} />
        </Match>
        <Match when={props.shown?.page === 'not-answering' && props.shown}>
          {(shown) => (
            <>
              <h1>{words.notAnswering.heading}</h1>
              <p>{words.notAnswering.says}</p>
              <p role="status">{words.notAnswering.again(shown().retry_in_s)}</p>
              <p class="actions">
                <Button label={words.tryAgain} command="try_again" primary />
                <Button label={words.openInBrowser} command="open_in_browser" />
              </p>
              <Command text={words.notAnswering.command} />
            </>
          )}
        </Match>
        <Match when={props.shown?.page === 'problem' && props.shown}>
          {(shown) => (
            <>
              <h1>{words.problem.heading}</h1>
              <p>
                <Prose text={problems[shown().state] ?? words.problem.unknown} />
              </p>
              <Show when={shown().fire}>{(fire) => <Said fire={fire()} />}</Show>
              <p class="actions">
                <Button label={words.tryAgain} command="try_again" primary />
              </p>
            </>
          )}
        </Match>
        <Match when={props.shown?.page === 'about' && props.shown}>
          {(shown) => (
            <>
              <h1>{words.about.heading}</h1>
              <dl class="facts">
                <div class="fact">
                  <dt>{words.about.shell}</dt>
                  <dd>
                    <code>{shown().about.shell}</code>
                  </dd>
                </div>
                <div class="fact">
                  <dt>{words.about.fire}</dt>
                  <dd>
                    <code>{shown().about.fire ?? '—'}</code>
                  </dd>
                </div>
              </dl>
              <Show when={shown().about.older}>
                <p class="notice">{words.about.older}</p>
              </Show>
              <p>{words.about.licence}</p>
              <p>{words.about.warranty}</p>
              <p class="quiet">{words.about.trademark}</p>
            </>
          )}
        </Match>
      </Switch>
    </main>
  );
}
