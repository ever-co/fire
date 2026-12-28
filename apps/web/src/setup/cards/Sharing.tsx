// SPDX-License-Identifier: Apache-2.0
// Sharing anonymous benchmark results (spec F18, D-F18-10, D-F18-14, D-F18-16; spec F13, AR-F13-40;
// spec F14, D-F14-19): the switch's state as `GET /fire/v1/sharing` states it, with the server's own
// sentence of what is shared; the next payload exactly as it would leave the machine, drawn as the
// text it arrived as; and the receipts of what was sent, in the document's order. Drawn by setup's
// welcome and ready step and by the dashboard's settings, which add the switch's controls.

import { For, Show, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Receipts, SharePreview, SharingStatus } from '../../shared/api/fire-v1.gen';
import { Fact, Facts, Id, Moment, Prose, Term, Theirs, Value } from '../../shared/ui/pieces';

const w = words.sharing;

/** Whether results are shared now, in one sentence: on, off, or nothing sent until someone chooses. */
export function SharingState(props: { status: SharingStatus }): JSX.Element {
  return (
    <p class="lead">
      {props.status.results ? w.on : w.off}{' '}
      <Show when={props.status.shown_at === undefined || props.status.shown_at === null}>{w.notChosen}</Show>
    </p>
  );
}

/** What is shared, in the server's own sentence (D-F13-16). */
export function SharingWhat(props: { status: SharingStatus }): JSX.Element {
  return (
    <p>
      <Theirs>
        <Prose text={props.status.what} />
      </Theirs>
    </p>
  );
}

/** Everything else the status says: who chose, when, where rows go, what waits, the last exchange. */
export function SharingFacts(props: { status: SharingStatus }): JSX.Element {
  const status = (): SharingStatus => props.status;
  return (
    <Facts>
      <Fact label={w.chosenAt}>
        <Show when={status().shown_at} fallback={<span class="quiet">{w.never}</span>}>
          {(at) => <Moment at={at()} />}
        </Show>
      </Fact>
      <Show when={status().decided_by}>
        {(by) => (
          <Fact label={w.decidedBy}>
            <Term name="DecidedBy" word={by()} />
          </Fact>
        )}
      </Show>
      <Show when={status().on_since}>
        {(at) => (
          <Fact label={w.onSince}>
            <Moment at={at()} />
          </Fact>
        )}
      </Show>
      <Fact label={w.endpoint}>
        <Show when={status().endpoint} fallback={<span class="quiet">{w.noEndpoint}</span>}>
          {(endpoint) => <Value>{endpoint()}</Value>}
        </Show>
      </Fact>
      <Fact label={w.queued}>
        <Value>{String(status().queued)}</Value>
      </Fact>
      <Show when={status().last_exchange}>
        {(last) => (
          <Fact label={w.lastExchange}>
            <Moment at={last().at} /> · {w.answered} <Value>{String(last().status)}</Value> · {w.accepted} <Value>{String(last().accepted)}</Value> ·{' '}
            {w.rejected} <Value>{String(last().rejected)}</Value> · <Id>{last().receipt_id}</Id>
          </Fact>
        )}
      </Show>
      <Show when={status().last_failure}>
        {(failure) => (
          <Fact label={w.lastFailure}>
            <Term name="SendFailure" word={failure()} />
          </Fact>
        )}
      </Show>
      <Show when={status().next_attempt}>
        {(at) => (
          <Fact label={w.nextAttempt}>
            <Moment at={at()} />
          </Fact>
        )}
      </Show>
    </Facts>
  );
}

/**
 * The next payload (D-F14-19, D-F18-14): each envelope's body as the string that would be sent, with
 * its digest, the release and the records it carries; then each record held back, with its code.
 */
export function SharePreviewShown(props: { preview: SharePreview }): JSX.Element {
  return (
    <>
      <p>{w.previewSays}</p>
      <Show when={props.preview.envelopes.length > 0} fallback={<p class="quiet">{w.nothingQueued}</p>}>
        <For each={props.preview.envelopes}>
          {(envelope) => (
            <div class="envelope">
              <Facts>
                <Fact label={w.release}>
                  <Term name="Channel" word={envelope.kb.channel} /> <Value>{String(envelope.kb.release)}</Value>
                </Fact>
                <Fact label={w.digest}>
                  <Id>{envelope.body_sha256}</Id>
                </Fact>
              </Facts>
              <pre class="payload" tabindex="0" aria-label={w.payloadLabel}>
                {envelope.body}
              </pre>
              <Show when={(envelope.dropped_flags ?? []).length > 0}>
                <p>{w.droppedFlags}</p>
                <ul class="plain">
                  <For each={envelope.dropped_flags}>
                    {(flag) => (
                      <li>
                        <Value>{flag}</Value>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            </div>
          )}
        </For>
      </Show>
      <h3>{w.notShared}</h3>
      <Show when={props.preview.not_shared.length > 0} fallback={<p class="quiet">{w.noneHeldBack}</p>}>
        <ul class="plain">
          <For each={props.preview.not_shared}>
            {(record) => (
              <li>
                <Id>{record.record_id}</Id> · <Moment at={record.at} /> · <Term name="NotShared" word={record.code} />
              </li>
            )}
          </For>
        </ul>
      </Show>
    </>
  );
}

/** Every exchange with the ingest, in the document's order (newest first), each body as it was sent. */
export function ReceiptsShown(props: { receipts: Receipts }): JSX.Element {
  return (
    <Show when={props.receipts.receipts.length > 0} fallback={<p class="quiet">{w.noReceipts}</p>}>
      <ol class="plain">
        <For each={props.receipts.receipts}>
          {(receipt) => (
            <li>
              <Facts>
                <Fact label={w.sentAt}>
                  <Moment at={receipt.at} />
                </Fact>
                <Fact label={w.endpoint}>
                  <Value>{receipt.endpoint}</Value>
                </Fact>
                <Fact label={w.answered}>
                  <Value>{String(receipt.status)}</Value>
                </Fact>
                <Fact label={w.digest}>
                  <Id>{receipt.body_sha256}</Id>
                </Fact>
                <Show when={receipt.refused}>
                  {(refused) => (
                    <Fact label={w.refused}>
                      <Term name="EnvelopeRefusal" word={refused()} />
                    </Fact>
                  )}
                </Show>
              </Facts>
              <details>
                <summary>{w.body}</summary>
                <pre class="payload" tabindex="0" aria-label={w.sentLabel}>
                  {receipt.body}
                </pre>
              </details>
            </li>
          )}
        </For>
      </ol>
    </Show>
  );
}
