// SPDX-License-Identifier: Apache-2.0
// Step 2, the knowledge base (spec F13, D-F13-34, D-F13-35): what is in use, and fetching it —
// `POST /fire/v1/kb/sync`, followed to its end by the operation's events. A release whose model
// candidates are not on this machine offers them by a button that says their size (D-F13-100,
// F12 D-F12-145): the page fetches nothing by itself.

import { Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import { size } from '../../shared/format';
import type { KbStatus, Operation, Status } from '../../shared/api/fire-v1.gen';
import { useFire, type Sent } from '../fire';
import { KnowledgeSection } from '../sections/Knowledge';
import { OperationShown, operationOf } from './Operation';
import { SentShown } from './Sent';

export function KnowledgeCard(props: {
  kb: Outcome<KbStatus> | undefined;
  status: Outcome<Status> | undefined;
  operation: Operation | null | undefined;
  sync: { state: Sent<Operation>; send: () => void };
  candidates?: { state: Sent<Operation>; send: () => void } | undefined;
}): JSX.Element {
  const fire = useFire();
  const running = (): boolean => props.operation?.state === 'running';
  /** The release's tier, when it has one that is not on this machine: its size, to fetch it by. */
  const tierToFetch = (): number | undefined => {
    const kb = props.kb;
    const tier = kb?.kind === 'document' ? kb.document.candidates : undefined;
    return tier !== undefined && tier !== null && !tier.on_disk && tier.bytes !== undefined && tier.bytes !== null ? tier.bytes : undefined;
  };
  return (
    <>
      <KnowledgeSection kb={props.kb} status={props.status} />
      <OperationShown operation={operationOf(props.operation, 'kb_sync')} />
      <Show when={fire.serves('kb_sync') === true}>
        <p class="actions">
          <button type="button" disabled={running() || props.sync.state.kind === 'sending'} onClick={() => props.sync.send()}>
            {words.knowledgeCard.sync}
          </button>
        </p>
        <SentShown state={props.sync.state} asked={words.knowledgeCard.asked} />
      </Show>
      <OperationShown operation={operationOf(props.operation, 'kb_candidates')} />
      <Show when={fire.serves('kb_candidates') === true && props.candidates !== undefined && tierToFetch()}>
        {(bytes) => (
          <>
            <p class="actions">
              <button
                type="button"
                disabled={running() || props.candidates?.state.kind === 'sending'}
                onClick={() => props.candidates?.send()}
              >
                {words.knowledgeCard.candidates({ size: size(bytes()) })}
              </button>
            </p>
            <SentShown state={props.candidates?.state ?? { kind: 'idle' }} asked={words.knowledgeCard.candidatesAsked} />
          </>
        )}
      </Show>
    </>
  );
}
