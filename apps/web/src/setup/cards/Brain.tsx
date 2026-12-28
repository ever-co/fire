// SPDX-License-Identifier: Apache-2.0
// Step 3, the brain (spec F13, D-F13-37): the brains of the knowledge base in its order, the one
// the settings name marked, each one this machine meets the minimum of with a button that chooses
// it; a run that waits for its brain, with the run's commands; and what a brain needs that the page
// cannot give — a sign-in to Ever, whose code and address the operation gives, or a key of the
// person's own, which only the command line takes.
//
// Choosing sends the kind the server says a choice of the row is (`choice`, F12 D-F12-86) and the
// row's id; a row that needs the terminal — a key of the person's own — is drawn with its command,
// and a row the server gives no kind with the sentence that `fire brain set` chooses it (D-F13-80).
// The page maps no word of the knowledge base to a kind.

import { createSignal, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { BrainChoice, BrainList, BrainRow, BrainSelection, Operation, RunRecord, SetupState } from '../../shared/api/fire-v1.gen';
import { count } from '../../shared/format';
import { meaning, Prose, Term, Theirs } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { BrainsSection } from '../sections/Brains';
import { Group } from '../sections/Section';
import { offered } from '../steps';
import { OperationShown, operationOf } from './Operation';
import { SentShown } from './Sent';

/** The choice a row stands for, as the server says (D-F13-80): none for a row it names no kind for, or one that needs the terminal. */
export function choiceOf(brain: BrainRow): BrainChoice | undefined {
  if (brain.choice === undefined || brain.choice === null || brain.needs === 'terminal') return undefined;
  return { kind: brain.choice, id: brain.id };
}

/** The sign-in's code in large type and its address as a link whose text is the whole address (D-F13-37). */
export function SignInShown(props: { operation: Operation }): JSX.Element {
  const w = words.brainCard;
  return (
    <Show when={props.operation.state === 'running' && props.operation.progress}>
      {(progress) => (
        <div class="sign-in">
          <p>{w.typeCode}</p>
          <p class="code" translate="no">
            {progress().user_code}
          </p>
          <p>
            {w.at}{' '}
            <a href={progress().verification_uri} target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer" translate="no">
              {progress().verification_uri}
            </a>
          </p>
          <p class="quiet">{w.codeLife({ seconds: count(progress().expires_in_s) })}</p>
        </div>
      )}
    </Show>
  );
}

export function BrainCard(props: {
  brains: Outcome<BrainList> | undefined;
  setup: SetupState | null | undefined;
  run: RunRecord | undefined;
  operation: Operation | null | undefined;
}): JSX.Element {
  const fire = useFire();
  const w = words.brainCard;
  const choosing = command<BrainSelection>();
  const signing = command<Operation>();
  const resuming = command<RunRecord>();
  const [chose, setChose] = createSignal<string>();
  const serves = (feature: string): boolean => fire.serves(feature) === true;
  const choose = (choice: BrainChoice, label: string): void => {
    setChose(label);
    void choosing.run(() => fire.send('/fire/v1/brain/selection', {}, choice));
  };
  const waiting = (): boolean => props.setup?.waiting === 'brain';
  // Nothing chosen yet: the default — no brain — is what Fire does until a person chooses (D-F13-91).
  const unchosen = (): boolean => props.brains?.kind === 'document' && (props.brains.document.selected === undefined || props.brains.document.selected === null);
  const runId = (): string | undefined => props.setup?.run_id ?? undefined;

  return (
    <>
      <Show when={waiting()}>
        <div class="notice" data-kind="waiting" role="status">
          <p class="lead">{w.waiting}</p>
          <Show when={props.run}>
            {(run) => (
              <p>
                <Term name="RunState" word={run().state} />
              </p>
            )}
          </Show>
          <Show when={offered(props.setup, 'resume') && runId()}>
            {(id) => (
              <p class="actions">
                <button
                  type="button"
                  disabled={resuming.state().kind === 'sending'}
                  onClick={() => void resuming.run(() => fire.send('/fire/v1/runs/{run_id}/resume', { run_id: id() }, null))}
                >
                  {w.carryOn}
                </button>
              </p>
            )}
          </Show>
          <SentShown state={resuming.state()} />
        </div>
      </Show>

      <BrainsSection
        brains={props.brains}
        choose={(brain) => {
          const choice = choiceOf(brain);
          return (
            <Show when={serves('brain_select')}>
              <Show
                when={brain.meets_minimum !== false && choice}
                fallback={
                  <p class="quiet">
                    <Show
                      when={brain.meets_minimum === false}
                      fallback={
                        <Show when={brain.needs === 'terminal' && brain.command} fallback={<Prose text={w.notThisPage} />}>
                          {(line) => (
                            <>
                              {w.inTerminal}{' '}
                              <code class="command" translate="no">{line()}</code>
                            </>
                          )}
                        </Show>
                      }
                    >
                      {w.belowNoChoice}
                    </Show>
                  </p>
                }
              >
                {(made) => (
                  <>
                    <Show when={brain.needs === 'sign_in'}>
                      <p class="quiet">{w.needsSignIn}</p>
                    </Show>
                    <p class="actions">
                      <button type="button" disabled={choosing.state().kind === 'sending'} onClick={() => choose(made(), brain.id)}>
                        {w.use}
                        <span class="visually-hidden">
                          {': '}
                          <Theirs>{brain.title}</Theirs>
                        </span>
                      </button>
                    </p>
                  </>
                )}
              </Show>
            </Show>
          );
        }}
      />
      <Show when={unchosen()}>
        <p class="notice" data-kind="missing">
          {w.defaultNone}
        </p>
      </Show>
      <Show when={serves('brain_select')}>
        <Group heading={w.noneHeading}>
          <Show when={unchosen()}>
            <p class="chosen">{w.defaultMark}</p>
          </Show>
          <p>
            <Theirs>
              <Prose text={meaning('BrainKind', 'none') ?? ''} />
            </Theirs>
          </p>
          <p class="actions">
            <button
              type="button"
              class={unchosen() ? 'primary' : undefined}
              disabled={choosing.state().kind === 'sending'}
              onClick={() => choose({ kind: 'none' }, 'none')}
            >
              {w.useNone}
            </button>
          </p>
        </Group>
        <Show when={chose() !== undefined}>
          <SentShown state={choosing.state()} asked={w.chosen} />
        </Show>
      </Show>

      <Show when={serves('sign_in')}>
        <Group heading={w.signInHeading}>
          <p>{w.signInWhy}</p>
          <p class="actions">
            <button type="button" disabled={signing.state().kind === 'sending'} onClick={() => void signing.run(() => fire.send('/fire/v1/auth/device', {}, null))}>
              {w.signIn}
            </button>
          </p>
          <SentShown state={signing.state()} />
          <OperationShown operation={operationOf(props.operation, 'sign_in')}>
            <Show when={operationOf(props.operation, 'sign_in')}>{(operation) => <SignInShown operation={operation()} />}</Show>
          </OperationShown>
        </Group>
      </Show>

      <Group heading={w.ownKeyHeading}>
        <p>
          <Prose text={w.ownKey} />
        </p>
      </Group>
    </>
  );
}
