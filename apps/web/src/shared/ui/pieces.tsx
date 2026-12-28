// SPDX-License-Identifier: Apache-2.0
// The small pieces every section is made of (spec F13, D-F13-14 to D-F13-17): a sentence with
// its commands marked, a fact with its label, a word of the contract with the server's sentence
// for it, a size, a moment, and the drawing of each way a request can end.

import { For, Match, Show, Switch, type JSX } from 'solid-js';

import type { Outcome, Refusal } from '../api/client';
import { vocabulary } from '../api/vocabulary.gen';
import { moment, size } from '../format';
import { common as words } from '../../i18n/locale';

/**
 * Text that is not the page's own (D-F13-50): a sentence a server, the knowledge base or a brain
 * wrote, in the language it came in, so that a screen reader reads it right. Never translated.
 */
export function Theirs(props: { children: JSX.Element; lang?: string | undefined }): JSX.Element {
  return <span lang={props.lang ?? 'en'}>{props.children}</span>;
}

/** A value a document holds — a name, a version, a word of a vocabulary — drawn as it is and not translated. */
export function Value(props: { children: JSX.Element }): JSX.Element {
  return <span translate="no">{props.children}</span>;
}

/** One piece of a sentence: plain text, or text one inline mark is put on. */
export interface Piece {
  mark: 'text' | 'code' | 'strong' | 'em';
  text: string;
}

/** The marks of emphasis, longest first, each with what it is drawn as. */
const EMPHASIS: readonly { mark: string; as: 'strong' | 'em' }[] = [
  { mark: '**', as: 'strong' },
  { mark: '*', as: 'em' }
];

/** Splits text that holds no code into plain text and emphasis. A mark with no partner stays as written. */
function emphasis(text: string): Piece[] {
  const pieces: Piece[] = [];
  let plain = '';
  let at = 0;
  while (at < text.length) {
    const opened = EMPHASIS.find((one) => text.startsWith(one.mark, at));
    // An opening mark is followed by something that is not a space, and closed later on the same terms.
    const inside = opened === undefined ? undefined : text.slice(at + opened.mark.length);
    const close = opened === undefined || inside === undefined || /^\s/.test(inside) ? -1 : closing(inside, opened.mark);
    if (opened === undefined || inside === undefined || close <= 0) {
      plain += text[at];
      at += 1;
      continue;
    }
    if (plain !== '') pieces.push({ mark: 'text', text: plain });
    plain = '';
    pieces.push({ mark: opened.as, text: inside.slice(0, close) });
    at += opened.mark.length + close + opened.mark.length;
  }
  if (plain !== '') pieces.push({ mark: 'text', text: plain });
  return pieces;
}

/** Where `mark` closes in `text`: an occurrence that a space does not precede and that is not part of a longer mark. */
function closing(text: string, mark: string): number {
  for (let at = text.indexOf(mark); at > 0; at = text.indexOf(mark, at + 1)) {
    const before = text[at - 1] ?? ' ';
    const after = text[at + mark.length];
    if (!/\s/.test(before) && before !== '*' && after !== '*') return at;
  }
  return -1;
}

/**
 * The inline marks of a sentence a document wrote (D-F13-87): `` `code` ``, `**strong**`,
 * `*emphasis*`, and the documentation's ``[`Name`]``, which is code. Everything else stays as
 * written; nothing is ever read as markup.
 */
export function marksOf(text: string): Piece[] {
  // The documentation's reference to a name is the name, as code.
  const plain = text.replace(/\[(`[^`]+`)\]/g, '$1');
  return plain.split('`').flatMap((part, index): Piece[] => (index % 2 === 1 ? [{ mark: 'code', text: part }] : emphasis(part)));
}

/** A sentence with its inline marks drawn as elements around text (D-F13-87). Text only: never markup. */
export function Prose(props: { text: string }): JSX.Element {
  return (
    <For each={marksOf(props.text)}>
      {(piece) => (
        <Switch fallback={<>{piece.text}</>}>
          <Match when={piece.mark === 'code'}>
            <code>{piece.text}</code>
          </Match>
          <Match when={piece.mark === 'strong'}>
            <strong>{piece.text}</strong>
          </Match>
          <Match when={piece.mark === 'em'}>
            <em>{piece.text}</em>
          </Match>
        </Switch>
      )}
    </For>
  );
}

/** A list of facts. Each child is a `Fact`. */
export function Facts(props: { children: JSX.Element }): JSX.Element {
  return <dl class="facts">{props.children}</dl>;
}

/** One fact: what it is, and its value. A value that is absent is said to be not reported. */
export function Fact(props: { label: string; children?: JSX.Element }): JSX.Element {
  return (
    <div class="fact">
      <dt>{props.label}</dt>
      <dd>{props.children}</dd>
    </div>
  );
}

/** A value that may be absent. Absent is never drawn as nought (D-F13-16). */
export function Maybe<T>(props: { value: T | null | undefined; children?: (value: T) => JSX.Element }): JSX.Element {
  return (
    <Show when={props.value !== null && props.value !== undefined} fallback={<span class="quiet">{words.notReported}</span>}>
      {props.children === undefined ? <Value>{String(props.value)}</Value> : props.children(props.value as T)}
    </Show>
  );
}

export function YesNo(props: { value: boolean | null | undefined }): JSX.Element {
  return <Maybe value={props.value}>{(value) => <>{value ? words.yes : words.no}</>}</Maybe>;
}

/** A byte count with its unit; the exact count stays in the element. */
export function Size(props: { bytes: number | null | undefined }): JSX.Element {
  return <Maybe value={props.bytes}>{(bytes) => <data value={String(bytes)}>{size(bytes)}</data>}</Maybe>;
}

/** A moment in the reader's time zone; the exact instant stays in the element. */
export function Moment(props: { at: string | null | undefined }): JSX.Element {
  return <Maybe value={props.at}>{(at) => <time datetime={at}>{moment(at)}</time>}</Maybe>;
}

/** An identifier the server wrote: drawn as it is, and allowed to break across lines. */
export function Id(props: { children: JSX.Element }): JSX.Element {
  return <code class="id">{props.children}</code>;
}

export type Vocabulary = keyof typeof vocabulary;

/** The server's sentence for a word of one of its closed vocabularies, or `undefined`. */
export function meaning(name: Vocabulary, word: string): string | undefined {
  const entries: readonly { word: string; means: string }[] = vocabulary[name];
  return entries.find((entry) => entry.word === word)?.means;
}

/**
 * A word of the contract with what the server says it means. The word is always there as text:
 * nothing is said by colour alone. A word this build of the page does not know is drawn anyway.
 */
export function Term(props: { name: Vocabulary; word: string | null | undefined }): JSX.Element {
  return (
    <Maybe value={props.word}>
      {(word) => (
        <span class="term">
          <strong class="word" translate="no">
            {word}
          </strong>
          <span class="means">
            {' — '}
            <Show when={meaning(props.name, word)} fallback={<Prose text={words.term.unknown} />}>
              {(means) => (
                <Theirs>
                  <Prose text={means()} />
                </Theirs>
              )}
            </Show>
          </span>
        </span>
      )}
    </Maybe>
  );
}

/** The codes of a refusal that it states: Fire's class, the cause, the HTTP status, the exit code (D-F13-17, D-F13-46). */
function codes(refusal: Refusal): { label: string; value: string; code: boolean }[] {
  const listed: { label: string; value: string; code: boolean }[] = [];
  if (refusal.code !== null) listed.push({ label: words.outcome.code, value: refusal.code, code: true });
  if (refusal.reason !== null) listed.push({ label: words.outcome.reason, value: refusal.reason, code: true });
  // An operation's failure arrives in a document, not as an answer: it has no HTTP status.
  if (refusal.status > 0) listed.push({ label: words.outcome.status, value: String(refusal.status), code: false });
  if (refusal.exitCode !== null && refusal.exitCode !== undefined) listed.push({ label: words.outcome.exitCode, value: String(refusal.exitCode), code: true });
  return listed;
}

/** A refusal, in the words of whoever refused, with its codes (D-F13-17). */
export function Refused(props: { refusal: Refusal; lead?: string | undefined }): JSX.Element {
  const byFire = (): boolean => props.refusal.by === 'fire';
  return (
    <div class="notice" data-kind="refused">
      <p class="lead">{props.lead ?? (byFire() ? words.outcome.refusedByFire : words.outcome.refusedByForwarder)}</p>
      <p>
        {byFire() ? words.outcome.fireSays : words.outcome.forwarderSays}{' '}
        <q lang="en">
          <Prose text={props.refusal.message} />
        </q>
      </p>
      <p class="codes">
        <For each={codes(props.refusal)}>
          {(one, index) => (
            <>
              {index() > 0 ? ', ' : ''}
              {one.label} {one.code ? <code>{one.value}</code> : one.value}
            </>
          )}
        </For>
      </p>
      <Show when={props.refusal.code === 'state_locked'}>
        <p>{words.outcome.locked}</p>
      </Show>
      <Show when={props.refusal.holder}>
        {(holder) => (
          <p class="codes">
            {words.outcome.holder} <code>{holder()}</code>
          </p>
        )}
      </Show>
      <Show when={props.refusal.holderPid !== null && props.refusal.holderPid !== undefined}>
        <p class="codes">
          {words.outcome.holderPid} <code>{props.refusal.holderPid}</code>
        </p>
      </Show>
    </div>
  );
}

/** Fire did not answer: who said so, and what starts it. */
export function Unreachable(props: { saidBy: 'forwarder' | 'browser'; message: string | null; reason: string | null }): JSX.Element {
  return (
    <div class="notice" data-kind="unreachable">
      <p class="lead">{words.outcome.unreachable}</p>
      <Show when={props.message !== null} fallback={<p>{words.outcome.unreachableByBrowser}</p>}>
        <p>
          {words.outcome.forwarderSays}{' '}
          <q lang="en">
            <Prose text={props.message ?? ''} />
          </q>
        </p>
      </Show>
      <Show when={props.saidBy === 'browser'}>
        <p>
          <Prose text={words.outcome.start} />
        </p>
      </Show>
      <Show when={props.reason !== null}>
        <p class="codes">
          {words.outcome.reason} <code>{props.reason}</code>
        </p>
      </Show>
    </div>
  );
}

export function Unexpected(props: { status: number }): JSX.Element {
  return (
    <div class="notice" data-kind="unexpected">
      <p class="lead">{words.outcome.unexpected}</p>
      <p class="codes">
        {words.outcome.unexpectedStatus} {props.status === 0 ? words.outcome.noStatus : props.status}
      </p>
    </div>
  );
}

/**
 * Draws one outcome: the document through `children`, and each other way a request can end in
 * its own words. `empty` names the refusals that mean "nothing here yet" for this part, with the
 * sentence the part puts before the server's; `none` names those that are the normal "there is
 * none yet", drawn as the part's sentence alone (D-F13-86).
 */
export function Shown<T>(props: {
  outcome: Outcome<T> | undefined;
  empty?: (refusal: Refusal) => string | undefined;
  none?: (refusal: Refusal) => string | undefined;
  children: (document: T) => JSX.Element;
}): JSX.Element {
  const none = (): string | undefined => (props.outcome?.kind === 'refused' ? props.none?.(props.outcome.refusal) : undefined);
  return (
    <Switch>
      <Match when={props.outcome === undefined}>
        <p class="quiet">{words.reading}</p>
      </Match>
      {/* Keyed: a new answer is a new document, and everything drawn from the old one is drawn again. */}
      <Match when={props.outcome?.kind === 'document' && props.outcome} keyed>
        {(outcome) => props.children(outcome.document)}
      </Match>
      <Match when={none()}>{(sentence) => <p>{sentence()}</p>}</Match>
      <Match when={props.outcome?.kind === 'refused' && props.outcome}>
        {(outcome) => <Refused refusal={outcome().refusal} lead={props.empty?.(outcome().refusal)} />}
      </Match>
      <Match when={props.outcome?.kind === 'unreachable' && props.outcome}>
        {(outcome) => <Unreachable saidBy={outcome().saidBy} message={outcome().message} reason={outcome().reason} />}
      </Match>
      <Match when={props.outcome?.kind === 'unexpected' && props.outcome}>
        {(outcome) => <Unexpected status={outcome().status} />}
      </Match>
    </Switch>
  );
}
