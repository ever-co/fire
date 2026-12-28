// SPDX-License-Identifier: Apache-2.0
// Step 1, the first run (spec F13, D-F13-35): what Fire will do here, what leaves the machine and
// to whom, whether results are shared, that every change can be undone, that Fire comes without a
// warranty (D-F13-105) — said before anything is fetched — and one button that starts: the knowledge base first, then the machine measured.
//
// Sharing (spec F18, D-F18-10; F13, AR-F13-40, D-F13-97): where `status.api_features` names
// `sharing`, the switch is drawn with the server's own sentence of what is shared and its state,
// and the next payload can be opened as the exact text that would be sent. Starting records the
// choice the person sees (`POST /fire/v1/sharing`, which sets `shown_at`): nothing is sent before
// that. A build that does not serve sharing says that it shares nothing, which is then true.

import { createResource, createSignal, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { SharingStatus } from '../../shared/api/fire-v1.gen';
import { Prose, Shown } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { Section } from '../sections/Section';
import { SentShown } from './Sent';
import { SharePreviewShown, SharingState, SharingWhat } from './Sharing';

/** Whether starting has to record the choice: nobody chose yet, or the person changed it. */
function toRecord(status: SharingStatus, choice: boolean): boolean {
  return status.offers.length > 0 && (status.shown_at === undefined || status.shown_at === null || choice !== status.results);
}

/** The switch as the welcome draws it: the server's sentence, a box ticked as the server says, and the payload. */
function WelcomeSharing(props: { status: SharingStatus; choice: boolean; onChoose: (results: boolean) => void }): JSX.Element {
  const fire = useFire();
  const w = words.welcome;
  const [opened, setOpened] = createSignal(false);
  const [preview] = createResource(
    () => (opened() ? fire.reading() : false),
    () => fire.read('/fire/v1/sharing/preview')
  );
  return (
    <fieldset class="sharing">
      <legend>{words.sharing.heading}</legend>
      <SharingWhat status={props.status} />
      <Show when={props.status.offers.length > 0} fallback={<SharingState status={props.status} />}>
        <p class="field">
          <input id="welcome-share" type="checkbox" checked={props.choice} onChange={(event) => props.onChoose(event.currentTarget.checked)} />{' '}
          <label for="welcome-share">{w.share}</label>
        </p>
        <p class="quiet">
          <Prose text={w.shareRecorded} />
        </p>
      </Show>
      <details onToggle={(event) => setOpened(event.currentTarget.open)}>
        <summary>{words.sharing.previewHeading}</summary>
        <Show when={opened()}>
          <Shown outcome={preview()}>{(document) => <SharePreviewShown preview={document} />}</Shown>
        </Show>
      </details>
    </fieldset>
  );
}

export function WelcomeCard(props: {
  onStart: (() => void) | undefined;
  starting: boolean;
  /** Whether the server serves sharing; `undefined` while status is being read. */
  servesSharing?: boolean | undefined;
  /** The switch, where sharing is served. */
  sharing?: Outcome<SharingStatus> | undefined;
}): JSX.Element {
  const fire = useFire();
  const w = words.welcome;
  const [chosen, setChosen] = createSignal<boolean>();
  const recording = command<SharingStatus>();
  const status = (): SharingStatus | undefined => (props.sharing?.kind === 'document' ? props.sharing.document : undefined);
  const choice = (): boolean => chosen() ?? status()?.results ?? false;
  const begin = async (start: () => void): Promise<void> => {
    const now = status();
    if (now !== undefined && toRecord(now, choice())) {
      const outcome = await recording.run(() => fire.send('/fire/v1/sharing', {}, { results: choice() }));
      if (outcome.kind !== 'document') return;
    }
    start();
  };
  return (
    <Section id="welcome" heading={w.heading}>
      <p class="lead">{w.what}</p>
      <ul>
        <li>
          <Prose text={props.servesSharing === true ? w.leavesSharing : w.leaves} />
        </li>
        <Show when={props.servesSharing === true} fallback={<li>{w.shares}</li>}>
          <li>
            <Shown outcome={props.sharing}>{(document) => <WelcomeSharing status={document} choice={choice()} onChoose={setChosen} />}</Shown>
          </li>
        </Show>
        <li>{w.undo}</li>
        <li>{w.warranty}</li>
      </ul>
      <Show
        when={props.onStart}
        fallback={
          <p class="quiet">
            <Prose text={w.cannotStart} />
          </p>
        }
      >
        {(start) => (
          <p class="actions">
            <button type="button" class="primary" disabled={props.starting || recording.state().kind === 'sending'} onClick={() => void begin(start())}>
              {w.start}
            </button>
          </p>
        )}
      </Show>
      <SentShown state={recording.state()} asked={null} />
    </Section>
  );
}
