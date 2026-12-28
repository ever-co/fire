// SPDX-License-Identifier: Apache-2.0
// Which step of the setup is open (spec F13, D-F13-34): one table over the server's own words,
// tried in order, the first row that holds opening its step. Nothing the page remembers takes
// part: what a person pressed is read back from the documents that came of it.
//
// The table is presentation — which panel to open for which of the server's words — and decides
// nothing about what Fire does. Which commands exist is `Status.setup.offers` (F12 D-F12-65);
// `commandSteps` only says on which step's card an offered command is drawn.

/** The ten steps, in the order of the timeline. */
export const STEPS = ['welcome', 'knowledge', 'brain', 'machine', 'what-for', 'review', 'setting-up', 'measured', 'ready', 'plan-again'] as const;
export type Step = (typeof STEPS)[number];

/** The commands `Status.setup.offers` may hold, in the fixed order of F12 D-F12-65. */
export const COMMANDS = ['plan', 'pick', 'answer', 'approve', 'cancel', 'resume', 'restart', 'undo'] as const;
export type Command = (typeof COMMANDS)[number];

/**
 * `Status.setup` (F12 D-F12-65), as far as the table reads it. Written from the spec's shape until
 * the generated types carry it; every field is the server's word, copied.
 */
export interface SetupState {
  run_id?: string | null;
  waiting?: string | null;
  offers: readonly string[];
  rerun?: { reason: string; planned_for: string; now: string } | null;
  writer?: string | null;
  holder_pid?: number | null;
}

/** `Status.operation` (F12 D-F12-62), as far as the table reads it. */
export interface Operation {
  kind: string;
  state: string;
  run_id?: string | null;
}

/** What the table reads: each value as one of the server's documents states it. */
export interface Situation {
  /** `Status.state`. */
  state: string;
  /** `Status.operation`: the one in hand, or the last that ended. */
  operation: Operation | null | undefined;
  /** `Status.setup`; absent from a server without a `Host`. */
  setup: SetupState | null | undefined;
  /** The state of the run `setup.run_id` names, from its own record. */
  run: string | undefined;
  /** Whether a release is in use: `false` only when the knowledge base answered `kb_not_synced`. */
  kbSynced: boolean;
  /** Whether the settings name a brain (`BrainList.selected`). */
  brainSelected: boolean;
  /** Whether the hardware class was worked out from the saved profile, not from a look just taken. */
  profileSaved: boolean;
}

/** The documents a situation is read from, each as far as it is needed. */
export interface Documents {
  status: { state: string; setup?: SetupState | null; operation?: Operation | null };
  /** How `GET /fire/v1/kb` ended: its document, or a refusal with its code, or no answer. */
  kb: { kind: 'document' } | { kind: 'refused'; code: string | null } | { kind: 'unreachable' | 'unexpected' };
  brains: { selected?: unknown } | undefined;
  /** `HardwareClass.profile`: `file` for the saved profile, `probed` for a look taken to answer. */
  profile: { file: unknown } | { probed: unknown } | undefined;
  /** The record of the run `status.setup.run_id` names. */
  run: { state: string } | undefined;
}

/** The situation, read from the documents and from nothing else. */
export function situation(documents: Documents): Situation {
  const setup = documents.status.setup;
  const named = setup?.run_id;
  return {
    state: documents.status.state,
    operation: documents.status.operation ?? undefined,
    setup,
    run: named === undefined || named === null ? undefined : documents.run?.state,
    kbSynced: !(documents.kb.kind === 'refused' && documents.kb.code === 'kb_not_synced'),
    brainSelected: documents.brains?.selected !== undefined && documents.brains.selected !== null,
    profileSaved: documents.profile !== undefined && 'file' in documents.profile
  };
}

const inHand = (now: Situation, kind: string): boolean => now.operation?.state === 'running' && now.operation.kind === kind;
const runIn = (now: Situation, ...states: string[]): boolean => now.run !== undefined && states.includes(now.run);

/** The rows of D-F13-34, in the order they are tried. */
export const ROWS: readonly { order: number; opens: Step; holds: (now: Situation) => boolean }[] = [
  { order: 1, opens: 'knowledge', holds: (now) => inHand(now, 'kb_sync') },
  { order: 2, opens: 'machine', holds: (now) => inHand(now, 'profile_save') },
  { order: 3, opens: 'brain', holds: (now) => inHand(now, 'sign_in') || now.setup?.waiting === 'brain' },
  { order: 4, opens: 'ready', holds: (now) => inHand(now, 'undo') },
  // An attended run waits on its question in PLAN (F09 D-F09-113): the question is on the review's step.
  { order: 5, opens: 'review', holds: (now) => runIn(now, 'REVIEW') || now.setup?.waiting === 'question' },
  // The run's order is EXECUTE, BENCH, TUNE, VERIFY, PUBLISH, DONE (F09): the charts are watched while they are made.
  { order: 6, opens: 'measured', holds: (now) => runIn(now, 'BENCH', 'TUNE', 'VERIFY', 'PUBLISH') },
  {
    order: 7,
    opens: 'setting-up',
    holds: (now) => runIn(now, 'EXECUTE', 'WAITING_APPROVAL', 'WAITING_REBOOT', 'ROLLING_BACK', 'FAILED', 'CANCELLED')
  },
  { order: 8, opens: 'plan-again', holds: (now) => now.setup?.rerun !== undefined && now.setup.rerun !== null },
  { order: 9, opens: 'ready', holds: (now) => runIn(now, 'DONE') },
  {
    order: 10,
    opens: 'welcome',
    holds: (now) => now.state === 'new' && (now.setup?.run_id === undefined || now.setup.run_id === null) && !now.kbSynced
  },
  { order: 11, opens: 'knowledge', holds: (now) => !now.kbSynced },
  { order: 12, opens: 'brain', holds: (now) => !now.brainSelected },
  { order: 13, opens: 'machine', holds: (now) => !now.profileSaved },
  { order: 14, opens: 'what-for', holds: () => true }
];

/** The step the server's words open, and the row that opened it. */
export function openStep(now: Situation): { step: Step; row: number } {
  const row = ROWS.find((one) => one.holds(now)) ?? ROWS[ROWS.length - 1];
  return { step: row?.opens ?? 'what-for', row: row?.order ?? ROWS.length };
}

/**
 * The steps whose cards draw a command when `offers` holds it. `plan` is "Plan" on step 5 and
 * "Plan again" on steps 6 and 10; carrying on is drawn where the run waits for it — its brain,
 * or its progress; undo is the undo card of a failed run and of Ready (D-F13-44).
 */
const DRAWN_ON: Record<Command, readonly Step[]> = {
  plan: ['what-for', 'review', 'plan-again'],
  pick: ['review'],
  answer: ['review'],
  approve: ['review'],
  cancel: ['setting-up', 'measured'],
  resume: ['brain', 'setting-up'],
  restart: ['setting-up'],
  undo: ['setting-up', 'ready']
};

export function commandSteps(command: Command): readonly Step[] {
  return DRAWN_ON[command];
}

/** Whether `offers` names a command. A word this page does not know is offered nowhere on it. */
export function offered(setup: SetupState | null | undefined, command: Command): boolean {
  return setup?.offers.includes(command) === true;
}
