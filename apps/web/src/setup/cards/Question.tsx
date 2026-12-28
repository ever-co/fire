// SPDX-License-Identifier: Apache-2.0
// The question a run waits on (spec F13, D-F13-39, D-F13-78; spec F09, D-F09-20, D-F09-113): read
// from the run's own journal — the last `question_asked` line that no answer followed — and drawn
// in its own words: a prepared question in the knowledge base's, a brain's question as text and
// labelled as the brain's, a pick with every candidate and why one was refused. Each option is a
// button, drawn only where `offers` holds `answer`, that sends `POST …/answers` with the card's
// name as the run names it in its journal line — the prepared question's id, or `free`, or `pick`
// (D-F09-113) — and the option as the card holds it. The page types nothing and works out nothing.

import { For, Match, Show, Switch, type JSX } from 'solid-js';

import { words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { Card, RunJournal, RunRecord, SetupState } from '../../shared/api/fire-v1.gen';
import { Id, Prose, Theirs } from '../../shared/ui/pieces';
import { command, useFire } from '../fire';
import { Section } from '../sections/Section';
import { offered } from '../steps';
import { SentShown } from './Sent';

/** The card a run waits on, and the slot it was asked for. */
export interface Pending {
  slot: string;
  card: Card;
}

/** The journal's last question that no answer followed (F09's `question_asked`, `question_answered`, `question_unanswered`). */
export function pendingQuestion(journal: Outcome<RunJournal> | undefined): Pending | undefined {
  if (journal?.kind !== 'document') return undefined;
  let pending: Pending | undefined;
  for (const record of journal.document.records) {
    const outputs = record.outputs ?? {};
    const code = outputs['code'];
    const slot = outputs['slot'];
    if (record.kind !== 'note' || typeof slot !== 'string') continue;
    if (code === 'question_asked' && typeof outputs['card'] === 'object' && outputs['card'] !== null) {
      pending = { slot, card: outputs['card'] as Card };
    }
    if ((code === 'question_answered' || code === 'question_unanswered') && pending?.slot === slot) pending = undefined;
  }
  return pending;
}

/** The name the run gives a card in its journal line, and the route takes as `question` (F09 D-F09-113). */
function nameOf(card: Card): string {
  return card.kind === 'prepared' ? card.id : card.kind;
}

export function QuestionCard(props: { journal: Outcome<RunJournal> | undefined; setup: SetupState | null | undefined }): JSX.Element {
  const fire = useFire();
  const w = words.questionCard;
  const answering = command<RunRecord>();
  const pending = (): Pending | undefined => pendingQuestion(props.journal);
  const runId = (): string | undefined => props.setup?.run_id ?? undefined;
  const may = (): boolean => offered(props.setup, 'answer') && runId() !== undefined;
  const answer = (card: Card, option: string): void => {
    const id = runId();
    if (id === undefined) return;
    void answering.run(() => fire.send('/fire/v1/runs/{run_id}/answers', { run_id: id }, { question: nameOf(card), option }));
  };
  const choice = (card: Card, option: string, label: JSX.Element): JSX.Element => (
    <Show when={may()} fallback={<li>{label}</li>}>
      <li>
        <button type="button" disabled={answering.state().kind === 'sending'} onClick={() => answer(card, option)}>
          {label}
        </button>
      </li>
    </Show>
  );
  return (
    <Show when={pending()}>
      {(asked) => (
        <Section id="question" heading={w.heading}>
          <p class="quiet">
            {w.forSlot} <Id>{asked().slot}</Id>
          </p>
          <Switch>
            <Match when={asked().card.kind === 'prepared' && (asked().card as Extract<Card, { kind: 'prepared' }>)}>
              {(card) => (
                <>
                  <p class="lead">
                    <Theirs>
                      <Prose text={card().text} />
                    </Theirs>
                  </p>
                  <ul class="answers">
                    <For each={card().options}>{(option) => choice(card(), option.id, <Theirs>{option.label}</Theirs>)}</For>
                  </ul>
                </>
              )}
            </Match>
            <Match when={asked().card.kind === 'free' && (asked().card as Extract<Card, { kind: 'free' }>)}>
              {(card) => (
                <>
                  <p>{w.brainAsks}</p>
                  {/* The brain's own text, drawn as text and never as markup (F07 D-F07-7). */}
                  <p class="lead">
                    <Theirs>{card().text}</Theirs>
                  </p>
                  <ul class="answers">
                    <For each={card().options}>{(option) => choice(card(), option, <Theirs>{option}</Theirs>)}</For>
                  </ul>
                </>
              )}
            </Match>
            <Match when={asked().card.kind === 'pick' && (asked().card as Extract<Card, { kind: 'pick' }>)}>
              {(card) => (
                <>
                  <p class="lead">{w.pick({ slot: card().slot })}</p>
                  <ul class="answers">
                    <For each={card().candidates}>
                      {(candidate) => (
                        <>
                          {choice(card(), candidate.id, <Id>{candidate.id}</Id>)}
                          <Show when={candidate.refused}>
                            {(refused) => (
                              <li class="quiet">
                                <Theirs>{refused()}</Theirs>
                              </li>
                            )}
                          </Show>
                        </>
                      )}
                    </For>
                  </ul>
                </>
              )}
            </Match>
          </Switch>
          <SentShown state={answering.state()} asked={w.answered} />
        </Section>
      )}
    </Show>
  );
}
