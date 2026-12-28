// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The question a run waits on, answered through the run (spec F13, D-F13-39, D-F13-78; spec F09,
// D-F09-113; F12 `AR-F09-24`): the card is read from the run's own journal, drawn in its own words
// — a brain's question labelled as the brain's — and each of its options is a button that sends
// the card's name and that option, copied from the card, and nothing else. A button is drawn only
// where `offers` holds `answer`.
//
// The journal lines are written from F09's shapes (`question_asked`, `question_answered`) until a
// recording of an attended run that asks one exists.

import type { JSX } from 'solid-js';
import { describe, expect, it } from 'vitest';

import { common, words } from '../../i18n/locale';
import type { Outcome } from '../../shared/api/client';
import type { RunJournal, SetupState } from '../../shared/api/fire-v1.gen';
import { all, draw, read } from '../../test/dom';
import { settled } from '../../test/wait';
import { FireProvider, type Fire } from '../fire';
import { pendingQuestion, QuestionCard } from './Question';

const RUN_ID = 'run_01M7GRTF7HQN2S8PFBCACN05YB';

interface Sent {
  route: string;
  parameters: Record<string, string>;
  body: unknown;
}

function standIn(answer: Outcome<unknown> = { kind: 'document', document: {} }): { fire: Fire; sent: Sent[] } {
  const sent: Sent[] = [];
  const fire: Fire = {
    read: () => Promise.resolve({ kind: 'unexpected', status: 0 }),
    send: (route, parameters, body) => {
      sent.push({ route, parameters: { ...parameters }, body });
      return Promise.resolve(answer as never);
    },
    serves: () => true,
    reading: () => 1
  };
  return { fire, sent };
}

let seq = 0;
const note = (outputs: Record<string, unknown>): RunJournal['records'][number] => {
  seq += 1;
  return { at: '2026-11-16T10:00:00Z', kind: 'note', run_id: RUN_ID, seq, state: 'PLAN', outputs };
};
const journalOf = (...records: RunJournal['records']): Outcome<RunJournal> => ({ kind: 'document', document: { total: records.length, records } });

const PREPARED = { kind: 'prepared', id: 'question.plugged-in', text: 'Is this laptop usually plugged in?', options: [{ id: 'yes', label: 'Yes, nearly always' }, { id: 'no', label: 'No, it runs on battery' }] };
const FREE = { kind: 'free', text: 'Which matters more to you, `speed` or memory?', options: ['Speed', 'Memory'] };
const PICK = { kind: 'pick', slot: 'text', candidates: [{ id: 'cand.one' }, { id: 'cand.two', refused: 'needs 9.00 GiB, and 8.00 GiB is usable' }] };
const waiting: SetupState = { run_id: RUN_ID, waiting: 'question', offers: ['plan', 'answer'] };

const card = (fire: Fire, journal: Outcome<RunJournal> | undefined, setup: SetupState = waiting): HTMLElement =>
  draw((): JSX.Element => (
    <FireProvider value={fire}>
      <QuestionCard journal={journal} setup={setup} />
    </FireProvider>
  ));
const buttons = (root: HTMLElement): HTMLButtonElement[] => all(root, 'button') as HTMLButtonElement[];

describe('the question a run waits on', () => {
  it("is the journal's last question that no answer followed, with its slot", () => {
    expect(pendingQuestion(journalOf(note({ code: 'release_recorded', kb_release: 53 })))).toBeUndefined();
    const asked = journalOf(note({ code: 'question_asked', slot: 'text', card: PREPARED }));
    expect(pendingQuestion(asked)).toEqual({ slot: 'text', card: PREPARED });
    const answered = journalOf(note({ code: 'question_asked', slot: 'text', card: PREPARED }), note({ code: 'question_answered', slot: 'text', option: 'yes' }));
    expect(pendingQuestion(answered)).toBeUndefined();
    const again = journalOf(
      note({ code: 'question_asked', slot: 'text', card: PREPARED }),
      note({ code: 'question_unanswered', slot: 'text' }),
      note({ code: 'question_asked', slot: 'text', card: FREE })
    );
    expect(pendingQuestion(again)).toEqual({ slot: 'text', card: FREE });
  });

  it("draws a prepared question in the knowledge base's words, and sends its id and the option's id", async () => {
    const { fire, sent } = standIn();
    const root = card(fire, journalOf(note({ code: 'question_asked', slot: 'text', card: PREPARED })));
    expect(read(root)).toContain('Is this laptop usually plugged in?');
    expect(root.querySelector('[lang="en"]')?.textContent).toContain('Is this laptop usually plugged in?');
    expect(buttons(root).map((button) => read(button))).toEqual(['Yes, nearly always', 'No, it runs on battery']);
    buttons(root)[1]?.click();
    expect(sent).toEqual([{ route: '/fire/v1/runs/{run_id}/answers', parameters: { run_id: RUN_ID }, body: { question: 'question.plugged-in', option: 'no' } }]);
    await settled(() => expect(read(root)).toContain(words.questionCard.answered));
  });

  it("labels a brain's question as the brain's, draws it as text, and sends the option as the card holds it", () => {
    const { fire, sent } = standIn();
    const root = card(fire, journalOf(note({ code: 'question_asked', slot: 'text', card: FREE })));
    expect(read(root)).toContain(words.questionCard.brainAsks);
    // As text: what is between backticks is not drawn as code.
    expect(root.querySelector('p.lead code')).toBeNull();
    expect(read(root)).toContain('Which matters more to you, `speed` or memory?');
    buttons(root)[0]?.click();
    expect(sent[0]?.body).toEqual({ question: 'free', option: 'Speed' });
  });

  it('draws a pick with every candidate and why one was refused, and sends the candidate', () => {
    const { fire, sent } = standIn();
    const root = card(fire, journalOf(note({ code: 'question_asked', slot: 'text', card: PICK })));
    expect(read(root)).toContain(words.questionCard.pick({ slot: 'text' }));
    expect(read(root)).toContain('needs 9.00 GiB, and 8.00 GiB is usable');
    expect(buttons(root).map((button) => read(button))).toEqual(['cand.one', 'cand.two']);
    buttons(root)[0]?.click();
    expect(sent[0]?.body).toEqual({ question: 'pick', option: 'cand.one' });
  });

  it('draws the question with no button where answer is not offered, and nothing where the run asks none', () => {
    const { fire, sent } = standIn();
    const root = card(fire, journalOf(note({ code: 'question_asked', slot: 'text', card: PREPARED })), { ...waiting, offers: ['plan'] });
    expect(read(root)).toContain('Is this laptop usually plugged in?');
    expect(buttons(root)).toEqual([]);
    expect(sent).toEqual([]);
    const none = card(fire, journalOf(note({ code: 'release_recorded', kb_release: 53 })));
    expect(read(none)).toBe('');
  });

  it("draws Fire's refusal when the run no longer waits on that question, and assumes nothing answered", async () => {
    const refused: Outcome<unknown> = {
      kind: 'refused',
      refusal: { by: 'fire', status: 409, code: 'conflict', reason: 'RUN_NOT_IN_STATE', message: 'The run does not wait on that question.', exitCode: 47 }
    };
    const { fire } = standIn(refused);
    const root = card(fire, journalOf(note({ code: 'question_asked', slot: 'text', card: PREPARED })));
    buttons(root)[0]?.click();
    await settled(() => expect(read(root)).toContain('RUN_NOT_IN_STATE'));
    expect(read(root)).toContain(`${common.outcome.exitCode} 47`);
    expect(read(root)).not.toContain(words.questionCard.answered);
  });
});
