// SPDX-License-Identifier: Apache-2.0
// Settings (spec F14, D-F14-18, D-F14-19): one page of parts, each from its own document and each
// changed only through its own route — Fire and its updates (F17's update document, "Check now" and
// "Install" where it offers them), start at sign-in, the knowledge base, the brain (the setup view's
// own cards), what the configuration is for, the models folder and the download rate, and sharing
// (F18's switch, first; its state; the next payload as the exact text; the receipts). A part whose
// feature this Fire does not name says so.

import { createResource, createSignal, For, Show, type JSX } from 'solid-js';

import { board as words, words as common } from '../../i18n/locale';
import type { Operation, Settings, SharingOffer, SharingStatus, UpdateMode, UpdateOffer, UpdateStatus } from '../../shared/api/fire-v1.gen';
import { vocabulary } from '../../shared/api/vocabulary.gen';
import { SentShown } from '../../setup/cards/Sent';
import { BrainCard } from '../../setup/cards/Brain';
import { KnowledgeCard } from '../../setup/cards/Knowledge';
import { ReceiptsShown, SharePreviewShown, SharingFacts, SharingState, SharingWhat } from '../../setup/cards/Sharing';
import { command } from '../../setup/fire';
import { Fact, Facts, Moment, Prose, Shown, Term, Theirs, Value, YesNo } from '../../shared/ui/pieces';
import { Section } from '../../setup/sections/Section';
import { useBoard } from '../board';
import { Confirm } from '../parts/Confirm';
import { readable, Served } from '../parts/Served';

const w = words.settings;
const s = common.sharing;

/** What the configuration in use was planned for: the intent of the run that published it (D-F14-18). */
function WhatFor(): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  const [active] = createResource(
    () => readable(fire.serves, 'active', fire.reading),
    () => fire.read('/fire/v1/active')
  );
  const published = (): string | undefined => {
    const outcome = active();
    return outcome?.kind === 'document' ? outcome.document.run_id : undefined;
  };
  const [run] = createResource(
    () => {
      const runId = published();
      return runId === undefined || fire.serves('runs') !== true ? false : { runId, reading: fire.reading() };
    },
    ({ runId }) => fire.read('/fire/v1/runs/{run_id}', { run_id: runId })
  );
  const workload = (constraints: Record<string, unknown>): string | undefined => {
    const value = constraints['workload'];
    return typeof value === 'string' ? value : undefined;
  };
  return (
    <Section id="settings-what-for" heading={w.whatFor}>
      <Served feature="active">
        <Shown outcome={active()} none={(refusal) => (refusal.code === 'not_found' ? w.noConfiguration : undefined)}>
          {() => (
            <Shown outcome={run()}>
              {(record) => (
                <Facts>
                  <Fact label={w.intent}>
                    <Term name="Intent" word={record.intent} />
                  </Fact>
                  <Fact label={w.workload}>
                    <Show when={workload(record.constraints)} fallback={<span class="quiet">{w.noWorkload}</span>}>
                      {(named) => <Value>{named()}</Value>}
                    </Show>
                  </Fact>
                </Facts>
              )}
            </Shown>
          )}
        </Shown>
      </Served>
      <p class="actions">
        <button type="button" onClick={() => board.openSetup()}>
          {w.planOther}
        </button>
      </p>
    </Section>
  );
}

/** How Fire is updated (F17): the mode, changed among the contract's words where writable. */
function UpdatesMode(props: { settings: Settings }): JSX.Element {
  const board = useBoard();
  const sending = command<unknown>();
  const [mode, setMode] = createSignal<UpdateMode>(props.settings.updates_mode.value);
  const writable = (): boolean => props.settings.updates_mode.writable && board.fire.serves('settings_write') === true;
  return (
    <>
      <Facts>
        <Fact label={w.updatesMode}>
          <Term name="UpdateMode" word={props.settings.updates_mode.value} />
        </Fact>
      </Facts>
      <Show when={writable()}>
        <p class="field">
          <label for="updates-mode">{w.modeLabel}</label>{' '}
          <select id="updates-mode" value={mode()} onChange={(event) => setMode(event.currentTarget.value as UpdateMode)}>
            <For each={vocabulary.UpdateMode}>
              {(entry) => (
                <option value={entry.word} translate="no">
                  {entry.word}
                </option>
              )}
            </For>
          </select>
        </p>
        <p class="actions">
          <button
            type="button"
            disabled={mode() === props.settings.updates_mode.value || sending.state().kind === 'sending'}
            onClick={() => void sending.run(() => board.fire.send('/fire/v1/settings', {}, { updates_mode: mode() }))}
          >
            {w.useMode}
          </button>
        </p>
        <SentShown state={sending.state()} asked={null} />
      </Show>
    </>
  );
}

/** Where models are kept: drawn as a value; a new folder applies to new downloads (`AR-F05-F14-2`). */
function Folder(props: { settings: Settings }): JSX.Element {
  return (
    <>
      <p>
        <Show when={props.settings.models_dir.value} fallback={w.folderUnderRoot}>
          {(folder) => <Value>{folder()}</Value>}
        </Show>
      </p>
      <p class="quiet">{w.folderStays}</p>
      <Show when={!props.settings.models_dir.writable}>
        <p class="quiet">{words.connect.notWritable}</p>
      </Show>
    </>
  );
}

/** Fire's own update (F17, D-F14-18): what runs, what is available, and "Check now" and "Install" where offered. */
function UpdatePart(props: { update: UpdateStatus }): JSX.Element {
  const board = useBoard();
  const check = command<Operation>();
  const install = command<Operation>();
  const offered = (offer: UpdateOffer): boolean => props.update.offers.includes(offer);
  return (
    <>
      <Facts>
        <Fact label={w.running}>
          <Value>{props.update.running.version}</Value>
        </Fact>
        <Fact label={words.overview.channel}>
          <Term name="Channel" word={props.update.channel} />
        </Fact>
        <Fact label={w.updatesMode}>
          <Term name="UpdateMode" word={props.update.mode} />
        </Fact>
        <Fact label={w.checks}>
          <YesNo value={props.update.checks} />
        </Fact>
        <Fact label={w.lastCheck}>
          <Show when={props.update.last_check} fallback={<span class="quiet">{w.neverChecked}</span>}>
            {(at) => <Moment at={at()} />}
          </Show>
        </Fact>
        <Show when={props.update.next_check}>
          {(at) => (
            <Fact label={w.nextCheck}>
              <Moment at={at()} />
            </Fact>
          )}
        </Show>
        <Show when={props.update.last_error}>
          {(failure) => (
            <Fact label={w.lastError}>
              <Theirs>
                <Prose text={failure().message} />
              </Theirs>{' '}
              · <Value>{failure().reason}</Value> · <Moment at={failure().at} />
            </Fact>
          )}
        </Show>
        <Fact label={w.install}>
          <Term name="InstallMethod" word={props.update.install.method} /> · <Term name="InstallScope" word={props.update.install.scope} />
        </Fact>
        <Show when={props.update.in_progress}>
          {(progress) => (
            <Fact label={w.inProgress}>
              <Term name="UpdatePhase" word={progress().phase} />
              <Show when={progress().deadline}>
                {(at) => (
                  <>
                    {' · '}
                    <Moment at={at()} />
                  </>
                )}
              </Show>
            </Fact>
          )}
        </Show>
        <Show when={props.update.last_outcome}>
          {(last) => (
            <Fact label={w.lastOutcome}>
              <Term name="UpdateOutcome" word={last().outcome} /> · <Value>{last().from}</Value> → <Value>{last().to}</Value> · <Moment at={last().at} />
            </Fact>
          )}
        </Show>
      </Facts>
      <Show when={props.update.available} fallback={<p class="quiet">{w.noneAvailable}</p>}>
        {(available) => (
          <Facts>
            <Fact label={w.available}>
              <Value>{available().version}</Value> · <Term name="Channel" word={available().channel} />
            </Fact>
            <Fact label={w.applies}>
              <Term name="UpdateApplies" word={available().applies} />
              <Show when={available().reason}>
                {(reason) => (
                  <>
                    {' · '}
                    <Value>{reason()}</Value>
                  </>
                )}
              </Show>
            </Fact>
            <Fact label={w.checkedAt}>
              <Moment at={available().checked_at} />
            </Fact>
          </Facts>
        )}
      </Show>
      <p class="actions">
        <Show when={offered('check')}>
          <button type="button" disabled={check.state().kind === 'sending'} onClick={() => void check.run(() => board.fire.send('/fire/v1/update/check', {}, null))}>
            {w.checkNow}
          </button>
        </Show>
        <Show when={offered('apply') && props.update.available}>
          {(available) => (
            <Confirm
              trigger={w.installTrigger}
              heading={w.installHeading}
              confirm={w.installTrigger}
              disabled={install.state().kind === 'sending'}
              onConfirm={() =>
                void install.run(() => board.fire.send('/fire/v1/update/apply', {}, { sequence: available().sequence, allow_layout: false, downgrade: false }))
              }
            >
              <p>
                <Value>{available().version}</Value> · {w.installSays}
              </p>
            </Confirm>
          )}
        </Show>
      </p>
      <SentShown state={check.state()} asked={null} />
      <SentShown state={install.state()} asked={null} />
    </>
  );
}

/** The switch (D-F14-19): turning sharing on is confirmed, turning it off is not; "Send now" where offered. */
function SharingSwitch(props: { status: SharingStatus }): JSX.Element {
  const board = useBoard();
  const switching = command<SharingStatus>();
  const sending = command<Operation>();
  const offered = (offer: SharingOffer): boolean => props.status.offers.includes(offer);
  const set = (results: boolean): void => void switching.run(() => board.fire.send('/fire/v1/sharing', {}, { results }));
  return (
    <>
      <Show when={offered('on')}>
        <p class="actions">
          <Confirm
            trigger={props.status.results ? s.keepOn : s.turnOn}
            heading={s.heading}
            confirm={props.status.results ? s.keepOn : s.turnOn}
            disabled={switching.state().kind === 'sending'}
            onConfirm={() => set(true)}
          >
            <p>{s.onSays}</p>
            <SharingWhat status={props.status} />
          </Confirm>{' '}
          <span class="quiet">{s.onSays}</span>
        </p>
      </Show>
      <Show when={offered('off')}>
        <p class="actions">
          <button type="button" disabled={switching.state().kind === 'sending'} onClick={() => set(false)}>
            {s.turnOff}
          </button>{' '}
          <span class="quiet">{s.offSays}</span>
        </p>
      </Show>
      <SentShown state={switching.state()} asked={null} />
      <Show when={offered('send')}>
        <p class="actions">
          <button type="button" disabled={sending.state().kind === 'sending'} onClick={() => void sending.run(() => board.fire.send('/fire/v1/sharing/send', {}, null))}>
            {s.sendNow}
          </button>{' '}
          <span class="quiet">{s.sendSays}</span>
        </p>
        <SentShown state={sending.state()} asked={null} />
      </Show>
    </>
  );
}

/** Sharing (D-F14-19): the switch first, then its state, the next payload and the receipts. */
function SharingPart(): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  const [status] = createResource(
    () => readable(fire.serves, 'sharing', fire.reading),
    () => fire.read('/fire/v1/sharing')
  );
  const [preview] = createResource(
    () => readable(fire.serves, 'sharing', fire.reading),
    () => fire.read('/fire/v1/sharing/preview')
  );
  const [receipts] = createResource(
    () => readable(fire.serves, 'sharing', fire.reading),
    () => fire.read('/fire/v1/sharing/receipts')
  );
  return (
    <Served feature="sharing">
      <Shown outcome={status()}>
        {(document) => (
          <>
            <SharingSwitch status={document} />
            <SharingState status={document} />
            <SharingWhat status={document} />
            <SharingFacts status={document} />
          </>
        )}
      </Shown>
      <h3>{s.previewHeading}</h3>
      <Shown outcome={preview()}>{(document) => <SharePreviewShown preview={document} />}</Shown>
      <h3>{s.receiptsHeading}</h3>
      <Shown outcome={receipts()}>{(document) => <ReceiptsShown receipts={document} />}</Shown>
    </Served>
  );
}

export function SettingsPage(): JSX.Element {
  const board = useBoard();
  const fire = board.fire;
  const [kb] = createResource(
    () => readable(fire.serves, 'kb', fire.reading),
    () => fire.read('/fire/v1/kb')
  );
  const [brains] = createResource(
    () => readable(fire.serves, 'brain', fire.reading),
    () => fire.read('/fire/v1/brain')
  );
  const [settings] = createResource(
    () => readable(fire.serves, 'settings', fire.reading),
    () => fire.read('/fire/v1/settings')
  );
  const [update] = createResource(
    () => readable(fire.serves, 'update', fire.reading),
    () => fire.read('/fire/v1/update')
  );
  const sync = command<Operation>();
  const sendSync = (): void => void sync.run(() => fire.send('/fire/v1/kb/sync', {}, null));
  return (
    <>
      <Section id="settings-fire" heading={w.fire}>
        <Show when={board.document()}>
          {(status) => (
            <Facts>
              <Fact label={words.overview.version}>
                <Value>{status().version}</Value>
              </Fact>
              <Fact label={words.overview.channel}>
                <Term name="Channel" word={status().channel} />
              </Fact>
            </Facts>
          )}
        </Show>
        <Served feature="update">
          <Shown outcome={update()}>{(document) => <UpdatePart update={document} />}</Shown>
        </Served>
        <Served feature="settings">
          <Shown outcome={settings()}>{(document) => <UpdatesMode settings={document} />}</Shown>
        </Served>
      </Section>
      <Section id="settings-sign-in" heading={w.atSignIn}>
        <Served feature="at_sign_in">{null}</Served>
      </Section>
      <Served feature="kb">
        <KnowledgeCard kb={kb()} status={board.status()} operation={board.document()?.operation} sync={{ state: sync.state(), send: sendSync }} />
      </Served>
      <Served feature="brain">
        <BrainCard brains={brains()} setup={board.document()?.setup} run={undefined} operation={board.document()?.operation} />
      </Served>
      <WhatFor />
      <Section id="settings-folder" heading={w.folder}>
        <Served feature="settings">
          <Shown outcome={settings()}>{(document) => <Folder settings={document} />}</Shown>
        </Served>
      </Section>
      <Section id="settings-sharing" heading={w.sharing}>
        <SharingPart />
      </Section>
    </>
  );
}
