// SPDX-License-Identifier: Apache-2.0
// A run's journal, as the knowledge base's recorded runs (spec F20, D-F20-55; the knowledge base's
// spec K16, `R-K16-4`; its `schema/1/run-log.schema.json`).
//
// The knowledge base marks a recipe variant verified by citing a run on real hardware as
// `run:<run_id>`, and keeps that run as one document, `ever-fire/run@1`, under `results/runs/`.
// Fire's own record of a run is its journal: each action of the plan is a `step` and a `result`
// record, naming the recipe and the variant it came from. This makes one document for each
// variant the run carried out, in the order the run reached it.

/** One record of a run's journal, as far as this reads it (`JournalRecord`). */
export interface JournalRecord {
  at?: string;
  kind: string;
  run_id?: string;
  duration_ms?: number;
  result?: string;
  step?: { id?: string; recipe?: string; variant?: string } | null;
  outputs?: Record<string, unknown> | null;
}

/** What the journal does not say: the system, the day, and Fire's version. */
export interface Where {
  /** `linux <distribution> <version>`, as the knowledge base writes a system. */
  os: string;
  /** The day the run ran, `YYYY-MM-DD`. */
  date: string;
  /** `fire --version`'s version. */
  fireVersion: string;
}

/** One recorded run of the knowledge base (`run-log.schema.json`). */
export interface RunLog {
  schema: 'ever-fire/run@1';
  run_id: string;
  source: 'ours';
  recipe: string;
  variant: string;
  class: string;
  os: string;
  date: string;
  outcome: 'ok' | 'failed';
  fire_version: string;
  kb_release?: number;
  steps: { id: string; result: 'ok' | 'failed' | 'skipped'; duration_ms?: number }[];
}

/** The forms the knowledge base's schema holds each member to (`common.schema.json`). */
export const FORMS = {
  run_id: /^[A-Za-z0-9_-]{6,64}$/,
  recipe: /^[a-z]+\.[a-z0-9]+([.-][a-z0-9]+)*\/(install|adopt|configure|serve|verify|benchmark|tune|update|uninstall|rollback)$/,
  slug: /^[a-z0-9]+(-[a-z0-9]+)*$/,
  class: /^[a-z0-9]+(-[a-z0-9]+)*\.(xs|s|m|l|xl|xxl)$/,
  os: /^(windows|linux|macos)( [A-Za-z0-9._-]+)*$/,
  date: /^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$/,
  version: /^[0-9A-Za-z][0-9A-Za-z.+_-]*$/
} as const;

/** The value of a note the run wrote, by its code. */
function noted(records: readonly JournalRecord[], code: string, member: string): unknown {
  return records.find((record) => record.kind === 'note' && record.outputs?.['code'] === code)?.outputs?.[member];
}

/** What a step's result says, in the words of the knowledge base's schema. */
function resultOf(result: string | undefined): 'ok' | 'failed' | 'skipped' {
  if (result === 'ok') return 'ok';
  if (result === 'skipped') return 'skipped';
  return 'failed';
}

/**
 * One document for each recipe variant the run carried out. A step that began and has no result
 * is a failed one: the run stopped in it. Throws when a member would not have the form the
 * knowledge base's schema asks, so that nothing it would refuse is handed on.
 */
export function runLogs(records: readonly JournalRecord[], where: Where): RunLog[] {
  const run = records.find((record) => typeof record.run_id === 'string')?.run_id;
  if (run === undefined) throw new Error('the journal names no run');
  const hardwareClass = noted(records, 'profile_recorded', 'hardware_class');
  if (typeof hardwareClass !== 'string') throw new Error('the journal records no hardware class (no profile_recorded note)');
  const release = noted(records, 'release_recorded', 'kb_release');

  // Each variant, in the order the run reached it, with its steps in order.
  const variants = new Map<string, { recipe: string; variant: string; steps: Map<string, { begun?: string; result?: JournalRecord }> }>();
  for (const record of records) {
    if ((record.kind !== 'step' && record.kind !== 'result') || record.step === null || record.step === undefined) continue;
    const { id, recipe, variant } = record.step;
    if (id === undefined || recipe === undefined || variant === undefined) continue;
    const key = `${recipe}#${variant}`;
    let held = variants.get(key);
    if (held === undefined) {
      held = { recipe, variant, steps: new Map() };
      variants.set(key, held);
    }
    const step = held.steps.get(id) ?? {};
    if (record.kind === 'step') step.begun = record.at;
    else step.result = record;
    held.steps.set(id, step);
  }

  const logs = [...variants.values()].map((held, index): RunLog => {
    const steps = [...held.steps.entries()].map(([id, step]) => {
      const result = step.result === undefined ? ('failed' as const) : resultOf(step.result.result);
      const duration = step.result?.duration_ms;
      return { id, result, ...(typeof duration === 'number' && Number.isInteger(duration) && duration >= 0 ? { duration_ms: duration } : {}) };
    });
    const log: RunLog = {
      schema: 'ever-fire/run@1',
      run_id: `${run}-${String(index + 1)}`,
      source: 'ours',
      recipe: held.recipe,
      variant: held.variant,
      class: hardwareClass,
      os: where.os,
      date: where.date,
      outcome: steps.every((step) => step.result !== 'failed') ? 'ok' : 'failed',
      fire_version: where.fireVersion,
      ...(typeof release === 'number' && Number.isInteger(release) && release >= 0 ? { kb_release: release } : {}),
      steps
    };
    return log;
  });

  for (const log of logs) {
    const wrong = (
      [
        ['run_id', log.run_id, FORMS.run_id],
        ['recipe', log.recipe, FORMS.recipe],
        ['variant', log.variant, FORMS.slug],
        ['class', log.class, FORMS.class],
        ['os', log.os, FORMS.os],
        ['date', log.date, FORMS.date],
        ['fire_version', log.fire_version, FORMS.version]
      ] as const
    ).filter(([, value, form]) => !form.test(value));
    for (const step of log.steps) if (!FORMS.slug.test(step.id)) throw new Error(`a step id the knowledge base's schema refuses: ${step.id}`);
    if (wrong.length > 0) throw new Error(`a run log the knowledge base's schema refuses: ${wrong.map(([name, value]) => `${name} "${value}"`).join(', ')}`);
  }
  return logs;
}

/** `linux <ID> <VERSION_ID>` from the text of `/etc/os-release`. */
export function osOf(osRelease: string): string {
  const value = (name: string): string | undefined => {
    const line = osRelease.split(/\r?\n/).find((one) => one.startsWith(`${name}=`));
    return line?.slice(name.length + 1).replace(/^"|"$/g, '');
  };
  return ['linux', value('ID'), value('VERSION_ID')].filter((part): part is string => part !== undefined && /^[A-Za-z0-9._-]+$/.test(part)).join(' ');
}
