// SPDX-License-Identifier: Apache-2.0
// The flows the recorder records a whole setup by (spec F13, D-F13-52; F12's path test), and the
// dashboard's sets recorded on the same stand-in (spec F14, D-F14-23).
//
// Each flow is what a person does on the page, as requests: what is read, each command with its
// body, and what the flow waits for before the next — an operation's end, a run's state. A step that
// needs something outside the page — the stand-in's boot changed, a profile swapped in, a second Fire
// command holding the lock — is a pause that says what to do, and the recorder goes on when Enter
// is pressed. Each is run against a `fire serve` on the stand-in, with a release trusted for
// development, `--artifact-source` and `--os-standin`, through the development forwarder.
//
// A flow names nothing of the knowledge base: what it chooses — a brain, a workload, a grant, the
// consents — it takes from the documents it read.

/** What a flow can do; each read and each command is recorded under its name, in order. */
export interface Recorder {
  get(name: string, path: string): Promise<unknown>;
  post(name: string, path: string, body?: unknown, options?: { keyed?: boolean }): Promise<{ status: number; document: unknown }>;
  /**
   * The same command twice at once, so that the second finds the first still at work: recorded as the one Fire
   * accepted, under `accepted`, and then the one it refused, under `refused`. Sent one after the other they meet
   * only when the machine is quick enough to send the second before the first has ended.
   */
  together(accepted: string, refused: string, path: string): Promise<void>;
  /** Reads status until `holds` is true of it; nothing of the waiting is recorded. */
  waitFor(what: string, holds: (status: Status) => boolean): Promise<Status>;
  /** Reads a run until `holds` is true of it; nothing of the waiting is recorded. */
  waitForRun(what: string, runId: string, holds: (run: { state: string }) => boolean): Promise<void>;
  /**
   * Reads a document until `holds` is true of it; nothing of the waiting is recorded. A path given as a function is
   * asked for again at each reading, for an address that names the moment it is read.
   */
  waitUntil(what: string, path: string | (() => string), holds: (document: unknown) => boolean): Promise<unknown>;
  /** Says what the person recording has to do, and waits for Enter. */
  pause(what: string): Promise<void>;
}

/** The parts of `Status` a flow reads. */
export interface Status {
  state: string;
  operation?: { kind: string; state: string } | null;
  setup?: { run_id?: string | null; waiting?: string | null; offers: string[]; rerun?: unknown } | null;
  endpoint?: unknown;
  api_features?: string[];
}

type Doc = Record<string, unknown>;
const field = <T>(document: unknown, name: string): T | undefined => (document !== null && typeof document === 'object' ? ((document as Doc)[name] as T) : undefined);
const ended = (kind: string) => (status: Status): boolean => status.operation?.kind === kind && status.operation.state !== 'running';
/** Nothing is planned or carried: the server would plan again (F12 D-F12-65). */
const free = (status: Status): boolean => status.setup?.offers.includes('plan') === true;

/** The run's own documents, each recorded under the run's name. */
async function runDocuments(recorder: Recorder, name: string, runId: string): Promise<{ plan: unknown; review: unknown }> {
  await recorder.get(name, `/fire/v1/runs/${runId}`);
  const plan = await recorder.get(`${name}.plan`, `/fire/v1/runs/${runId}/plan`);
  const review = await recorder.get(`${name}.review`, `/fire/v1/runs/${runId}/review`);
  await recorder.get(`${name}.journal`, `/fire/v1/runs/${runId}/journal`);
  return { plan, review };
}

/**
 * What the page reads beside the status on every load (F13 D-F13-71): the knowledge base, the brains, the machine
 * and its class, the catalogue, the workloads, what is served, the keys, what may be undone, and the documents of the
 * run `setup.run_id` names.
 * Recorded first, so that a replay of the set can load the page where the set begins.
 */
async function pageLoad(recorder: Recorder, status: unknown): Promise<void> {
  const reads: [string, string][] = [
    ['kb', '/fire/v1/kb'],
    ['brain', '/fire/v1/brain'],
    ['machine', '/fire/v1/machine'],
    ['catalog', '/fire/v1/catalog'],
    ['machine-class', '/fire/v1/machine/class'],
    ['workloads', '/fire/v1/workloads'],
    ['services', '/fire/v1/services'],
    ['active', '/fire/v1/active'],
    ['keys', '/fire/v1/keys'],
    ['undo', '/fire/v1/undo']
  ];
  // Sharing's switch, where it is served (spec F13, D-F13-97).
  if (field<string[]>(status, 'api_features')?.includes('sharing') === true) reads.push(['sharing', '/fire/v1/sharing']);
  for (const [name, path] of reads) await recorder.get(`load.${name}`, path);
  const runId = field<Doc>(status, 'setup')?.['run_id'];
  if (typeof runId !== 'string') return;
  for (const part of ['', 'plan', 'review', 'journal', 'tuning', 'bench']) {
    await recorder.get(part === '' ? 'load.run' : `load.run.${part}`, `/fire/v1/runs/${runId}${part === '' ? '' : `/${part}`}`);
  }
}

/** A plan request from the release's default workload, as step 5 sends it before a person changes anything. */
async function firstPlan(recorder: Recorder, name: string, more: Doc = {}): Promise<{ runId: string; asked: Doc }> {
  const workloads = await recorder.get(`${name}.workloads`, '/fire/v1/workloads');
  const workload = field<string>(workloads, 'default');
  const asked: Doc = { kind: 'setup', intent: 'balanced', ...(workload === undefined ? {} : { workload }) };
  const made = await recorder.post(name, '/fire/v1/runs', { ...asked, ...more }, { keyed: true });
  const runId = field<string>(made.document, 'run_id');
  if (runId === undefined) throw new Error(`${name}: no run was made`);
  await recorder.waitFor(`${name} in review`, (status) => status.setup?.run_id === runId && status.setup.waiting === 'approval');
  return { runId, asked };
}

/**
 * What the dashboard reads beside the status (spec F14, D-F14-7), where the status names each feature: recorded
 * under `<prefix>.<name>`, so that a replay of the set can draw every page where the set stands.
 */
async function dashboardLoad(recorder: Recorder, prefix: string, status: Status): Promise<void> {
  const features = status.api_features ?? [];
  const reads: [string, string, string][] = [
    ['capabilities', 'capabilities', '/fire/v1/capabilities'],
    ['services', 'services', '/fire/v1/services'],
    ['residency', 'residency', '/fire/v1/residency'],
    ['models', 'models', '/fire/v1/models'],
    ['catalog', 'catalog', '/fire/v1/catalog'],
    ['keys', 'keys', '/fire/v1/keys'],
    ['settings', 'settings', '/fire/v1/settings'],
    ['update', 'update', '/fire/v1/update'],
    ['sharing', 'sharing', '/fire/v1/sharing'],
    ['sharing-preview', 'sharing', '/fire/v1/sharing/preview'],
    ['sharing-receipts', 'sharing', '/fire/v1/sharing/receipts'],
    ['usage', 'usage', '/fire/v1/usage'],
    ['benchmarks', 'benchmarks', '/fire/v1/benchmarks'],
    ['kb', 'kb', '/fire/v1/kb'],
    ['brain', 'brain', '/fire/v1/brain'],
    ['active', 'active', '/fire/v1/active'],
    ['runs', 'runs', '/fire/v1/runs']
  ];
  for (const [name, feature, path] of reads) if (features.includes(feature)) await recorder.get(`${prefix}.${name}`, path);
}

/** The engine instances, as `/fire/v1/services` lists them. */
interface Instance {
  service_id: string;
  state: string;
  /** Since when it has been in that state. */
  since: string;
  offers?: string[];
}
/** How many of the machine's readings of the last fifteen minutes the dashboard's sets hold at least. */
const LIVE_READINGS = 3;

const instances = (services: unknown): Instance[] => field<Instance[]>(services, 'services') ?? [];
const offering =
  (act: string, id: string) =>
  (services: unknown): boolean =>
    instances(services).some((one) => one.service_id === id && one.offers?.includes(act) === true);
/**
 * The instance ready since another moment than `before` says. Fire answers a restart before the instance has
 * stopped, and until it has the instance is still ready, offering what it offered.
 */
const readyAgain = (id: string, before: unknown): ((services: unknown) => boolean) => {
  const instanceIn = (services: unknown): Instance | undefined => instances(services).find((one) => one.service_id === id);
  const since = instanceIn(before)?.since;
  return (services) => {
    const now = instanceIn(services);
    return now?.state === 'ready' && now.since !== since;
  };
};

/** The models' instances, as `/fire/v1/residency` lists them. */
interface Held {
  service_id: string;
  model: string;
  offers?: string[];
}
const held = (residency: unknown): Held[] => field<Held[]>(residency, 'instances') ?? [];
const modelOffering =
  (act: string, model: string) =>
  (residency: unknown): boolean =>
    held(residency).some((one) => one.model === model && one.offers?.includes(act) === true);

/** A plan from the release's default workload, approved as its review asks, carried to its end. */
async function servedConfiguration(recorder: Recorder): Promise<void> {
  const { runId } = await firstPlan(recorder, 'plan');
  const { plan, review } = await runDocuments(recorder, 'run', runId);
  const consent = (field<Doc[]>(review, 'consents') ?? []).map((need) => need['flag']);
  await recorder.post('approval', `/fire/v1/runs/${runId}/approval`, { actions_sha256: field<string>(plan, 'actions_sha256'), consent, reboot: 'later' });
  await recorder.waitForRun('the run to finish', runId, (run) => run.state === 'DONE' || run.state === 'FAILED');
  await recorder.waitFor('the server to be free again', free);
  await runDocuments(recorder, 'run-done', runId);
  await recorder.get('run-done.tuning', `/fire/v1/runs/${runId}/tuning`);
  await recorder.get('run-done.bench', `/fire/v1/runs/${runId}/bench`);
}

export const FLOWS: Record<string, (recorder: Recorder) => Promise<void>> = {
  /** A new root: status, sync, profile, brain selected, the judged catalogue for each workload. */
  async 'setup-first-run'(recorder) {
    const status = await recorder.get('status-new', '/fire/v1/status');
    // What the page reads beside the status on every load: nothing is served or set up yet.
    await recorder.get('services', '/fire/v1/services');
    await recorder.get('active', '/fire/v1/active');
    // Sharing's switch, where it is served (spec F13, D-F13-97): the page reads it on a load of a new root too.
    if (field<string[]>(status, 'api_features')?.includes('sharing') === true) await recorder.get('sharing', '/fire/v1/sharing');
    await recorder.get('kb-not-synced', '/fire/v1/kb');
    await recorder.post('kb-sync', '/fire/v1/kb/sync');
    await recorder.waitFor('the sync to end', ended('kb_sync'));
    await recorder.get('status-synced', '/fire/v1/status');
    await recorder.get('kb', '/fire/v1/kb');
    const brains = await recorder.get('brain', '/fire/v1/brain');
    const local = (field<Doc[]>(brains, 'brains') ?? []).find((brain) => brain['kind'] === 'local' && brain['meets_minimum'] !== false);
    await recorder.post('brain-selection', '/fire/v1/brain/selection', local === undefined ? { kind: 'none' } : { kind: 'local', id: local['id'] });
    await recorder.get('brain-selected', '/fire/v1/brain');
    await recorder.get('machine-class-quick', '/fire/v1/machine/class');
    await recorder.post('profile', '/fire/v1/machine/profile');
    await recorder.waitFor('the measurement to end', ended('profile_save'));
    await recorder.get('status-measured', '/fire/v1/status');
    await recorder.get('machine', '/fire/v1/machine');
    await recorder.get('machine-class', '/fire/v1/machine/class');
    await recorder.get('catalog', '/fire/v1/catalog');
    const workloads = await recorder.get('workloads', '/fire/v1/workloads');
    for (const workload of field<Doc[]>(workloads, 'workloads') ?? []) {
      await recorder.get(`judged-${String(workload['id'])}`, `/fire/v1/catalog/models?slot=text&intent=balanced&workload=${String(workload['id'])}`);
    }
  },

  /** A plan at S2 with a wider grant, the plan again at it, the approval, the prompt, a restart, DONE, a key. */
  async 'setup-elevated'(recorder) {
    await pageLoad(recorder, await recorder.get('status', '/fire/v1/status'));
    const { runId: first, asked } = await firstPlan(recorder, 'plan');
    const { review } = await runDocuments(recorder, 'run-1', first);
    const offer = (field<Doc[]>(review, 'steps') ?? []).map((step) => step['with_grant'] as Doc | null | undefined).find((one) => one !== undefined && one !== null);
    let runId = first;
    if (offer !== undefined) {
      // "Plan again with this permission": the same choices, and the class the step offers.
      const again = await recorder.post('plan-granted', '/fire/v1/runs', { ...asked, max_class: offer['class'] }, { keyed: true });
      runId = field<string>(again.document, 'run_id') ?? first;
      await recorder.waitFor('the second plan in review', (status) => status.setup?.run_id === runId && status.setup.waiting === 'approval');
    }
    const granted = await runDocuments(recorder, 'run-2', runId);
    const digest = field<string>(granted.plan, 'actions_sha256');
    const consent = (field<Doc[]>(granted.review, 'consents') ?? []).map((need) => need['flag']);
    await recorder.get('status-review', '/fire/v1/status');
    await recorder.post('approval', `/fire/v1/runs/${runId}/approval`, { actions_sha256: digest, consent, reboot: 'later' });
    await recorder.pause('Approve the stand-in helper’s prompt as the run reaches it (the stand-in answers yes when told to).');
    await recorder.waitForRun('the run to wait for a restart', runId, (run) => run.state === 'WAITING_REBOOT');
    await recorder.waitFor('the server to be free again', free);
    await recorder.get('status-waiting-reboot', '/fire/v1/status');
    await recorder.get('run-2-waiting', `/fire/v1/runs/${runId}`);
    // Carried on on the same boot, it still waits.
    await recorder.post('resume-same-boot', `/fire/v1/runs/${runId}/resume`);
    await recorder.waitFor('the server to be free again', free);
    await recorder.get('run-2-same-boot', `/fire/v1/runs/${runId}`);
    // "Restart now": the helper restarts the stand-in, which is a new boot of it (F12 D-F12-81).
    await recorder.post('restart', `/fire/v1/runs/${runId}/restart`);
    await recorder.waitFor('the server to be free again', free);
    await recorder.get('status-restarted', '/fire/v1/status');
    await recorder.post('resume-after-boot', `/fire/v1/runs/${runId}/resume`);
    await recorder.waitForRun('the run to finish', runId, (run) => run.state === 'DONE' || run.state === 'FAILED');
    await recorder.waitFor('the server to be free again', free);
    await recorder.get('status-done', '/fire/v1/status');
    await runDocuments(recorder, 'run-2-done', runId);
    await recorder.get('run-2.bench', `/fire/v1/runs/${runId}/bench`);
    await recorder.get('run-2.tuning', `/fire/v1/runs/${runId}/tuning`);
    await recorder.get('calibration', '/fire/v1/machine/calibration');
    await recorder.get('services', '/fire/v1/services');
    await recorder.get('active', '/fire/v1/active');
    await recorder.post('key', '/fire/v1/keys', { name: 'Set up from the browser' }, { keyed: true });
    await recorder.get('keys', '/fire/v1/keys');
  },

  /**
   * The lock held by another process; an approval refused four ways; a second operation; a cancel while the run is
   * carried; a prompt declined. Recorded on a new root synced beforehand, with the server started with
   * `--download-rate` so that a download is slow enough to be caught in.
   */
  async 'setup-refusals'(recorder) {
    await pageLoad(recorder, await recorder.get('status', '/fire/v1/status'));
    // Before the page has written, another Fire command can hold the root (F12 D-F12-60).
    await recorder.pause('Run `fire state hold --seconds 30` on this root in another terminal, then press Enter while it holds the lock.');
    await recorder.post('plan-locked', '/fire/v1/runs', { kind: 'setup', intent: 'balanced' }, { keyed: true });
    await recorder.get('status-locked', '/fire/v1/status');
    await recorder.pause('Let `fire state hold` end, then press Enter.');
    const { runId, asked } = await firstPlan(recorder, 'plan');
    const { plan, review } = await runDocuments(recorder, 'run-1', runId);
    const digest = field<string>(plan, 'actions_sha256') ?? '';
    const consent = (field<Doc[]>(review, 'consents') ?? []).map((need) => need['flag']);
    await recorder.post('approval-wrong-digest', `/fire/v1/runs/${runId}/approval`, { actions_sha256: '0'.repeat(64), consent, reboot: 'later' });
    if (consent.length > 0) await recorder.post('approval-consent-missing', `/fire/v1/runs/${runId}/approval`, { actions_sha256: digest, consent: [], reboot: 'later' });
    await recorder.post('approval-restart-not-granted', `/fire/v1/runs/${runId}/approval`, { actions_sha256: digest, consent, reboot: 'now' });
    await recorder.post('restart-not-waiting', `/fire/v1/runs/${runId}/restart`);
    await recorder.post('cancel-in-review', `/fire/v1/runs/${runId}/cancel`);
    await recorder.together('kb-sync', 'kb-sync-again', '/fire/v1/kb/sync');
    await recorder.waitFor('the sync to end', ended('kb_sync'));
    // The plan carried, and cancelled while it is: during its first step, the engine's download, which the server's
    // `--download-rate` holds to about half a minute. Cancelled as soon as it is offered, it lands before or after the
    // run enters EXECUTE as the machine's load decides; the flow waits — recording nothing — for the journal's first
    // step record, so that the cancel always stops a step.
    await recorder.post('approval', `/fire/v1/runs/${runId}/approval`, { actions_sha256: digest, consent, reboot: 'later' });
    await recorder.waitUntil('the run’s first step to begin', `/fire/v1/runs/${runId}/journal`, (journal) =>
      (field<Doc[]>(journal, 'records') ?? []).some((record) => record['kind'] === 'step')
    );
    await recorder.waitFor('the run to be cancellable', (status) => status.setup?.offers.includes('cancel') === true);
    await recorder.get('status-carrying', '/fire/v1/status');
    await recorder.post('cancel', `/fire/v1/runs/${runId}/cancel`);
    await recorder.waitForRun('the run to be cancelled', runId, (run) => run.state === 'CANCELLED');
    await recorder.waitFor('the server to be free again', free);
    await recorder.get('status-cancelled', '/fire/v1/status');
    await runDocuments(recorder, 'run-1-cancelled', runId);
    await recorder.post('cancel-again', `/fire/v1/runs/${runId}/cancel`);
    // The plan again at the class its review offers, so that a step asks the system's prompt, which is declined.
    const offer = (field<Doc[]>(review, 'steps') ?? []).map((step) => step['with_grant'] as Doc | null | undefined).find((one) => one !== undefined && one !== null);
    if (offer === undefined) throw new Error('the review offers no grant: record this set on the elevated fixture');
    const again = await recorder.post('plan-granted', '/fire/v1/runs', { ...asked, max_class: offer['class'] }, { keyed: true });
    const elevated = field<string>(again.document, 'run_id');
    if (elevated === undefined) throw new Error('no second run was made');
    await recorder.waitFor('the second plan in review', (status) => status.setup?.run_id === elevated && status.setup.waiting === 'approval');
    const granted = await runDocuments(recorder, 'run-2', elevated);
    await recorder.pause('Tell the stand-in helper to decline its prompt (write `decline` into the stand-in’s `prompt` file), then press Enter.');
    await recorder.post('approval-2', `/fire/v1/runs/${elevated}/approval`, {
      actions_sha256: field<string>(granted.plan, 'actions_sha256'),
      consent: (field<Doc[]>(granted.review, 'consents') ?? []).map((need) => need['flag']),
      reboot: 'later'
    });
    await recorder.waitForRun('the declined prompt to fail the run', elevated, (run) => run.state === 'FAILED');
    await recorder.waitFor('the server to be free again', free);
    await recorder.get('status-declined', '/fire/v1/status');
    await runDocuments(recorder, 'run-2-declined', elevated);
  },

  /** The runs with effects, an undo without the models and one with them, and the report. */
  async 'setup-undo'(recorder) {
    await pageLoad(recorder, await recorder.get('status', '/fire/v1/status'));
    const list = await recorder.get('undo-list', '/fire/v1/undo');
    const runs = (field<Doc[]>(list, 'runs') ?? []).filter((run) => run['may_undo'] === true);
    const first = runs[0];
    if (first === undefined) throw new Error('the root holds no run that may be undone: record setup-elevated on it first');
    await recorder.post('undo', `/fire/v1/runs/${String(first['run_id'])}/undo`, { models: false });
    await recorder.waitFor('the undo to end', ended('undo'));
    await recorder.get('status-undone', '/fire/v1/status');
    const after = await recorder.get('undo-list-after', '/fire/v1/undo');
    const next = (field<Doc[]>(after, 'runs') ?? []).find((run) => run['may_undo'] === true);
    if (next !== undefined) {
      await recorder.post('undo-models', `/fire/v1/runs/${String(next['run_id'])}/undo`, { models: true });
      await recorder.waitFor('the second undo to end', ended('undo'));
      await recorder.get('status-undone-models', '/fire/v1/status');
    }
  },

  /** A profile swapped in after DONE: `rerun`, and the new plan. */
  async 'setup-rerun'(recorder) {
    await pageLoad(recorder, await recorder.get('status-done', '/fire/v1/status'));
    await recorder.pause('Swap another recorded profile in through the stand-in, then press Enter.');
    const status = await recorder.waitFor('the server to say the machine changed', (now) => now.setup?.rerun !== undefined && now.setup.rerun !== null);
    await recorder.get('status-rerun', '/fire/v1/status');
    const published = status.setup?.run_id;
    if (published === undefined || published === null) throw new Error('the status names no published run');
    const run = await recorder.get('run-published', `/fire/v1/runs/${published}`);
    const workload = field<Doc>(run, 'constraints')?.['workload'];
    const made = await recorder.post('plan-again', '/fire/v1/runs', { kind: 'setup', intent: field<string>(run, 'intent'), ...(typeof workload === 'string' ? { workload } : {}) }, { keyed: true });
    const runId = field<string>(made.document, 'run_id');
    if (runId !== undefined) {
      await recorder.waitFor('the new plan in review', (now) => now.setup?.run_id === runId && now.setup.waiting === 'approval');
      await runDocuments(recorder, 'run-new', runId);
      await recorder.get('machine-class-new', '/fire/v1/machine/class');
    }
  },
  /**
   * A configuration served by the stand-in engine (spec F14, D-F14-23): every document the dashboard reads, an
   * engine instance stopped, started and restarted, a model unloaded and loaded, a key made and revoked, and the
   * stream throughout, with its `status`, `services` and `sample` events.
   */
  async 'dash-served'(recorder) {
    await pageLoad(recorder, await recorder.get('status-new', '/fire/v1/status'));
    await servedConfiguration(recorder);
    const status = (await recorder.get('status', '/fire/v1/status')) as Status;
    await dashboardLoad(recorder, 'board', status);
    const services = await recorder.get('services', '/fire/v1/services');
    for (const [index, one] of instances(services).entries()) await recorder.get(`logs-${String(index + 1)}`, `/fire/v1/services/${one.service_id}/logs`);
    // One engine instance, by what it offers: stopped, started, restarted.
    const first = instances(services).find((one) => one.offers?.includes('stop') === true);
    if (first === undefined) throw new Error('no engine instance offers a stop: is a configuration served?');
    const id = first.service_id;
    await recorder.post('service-stop', `/fire/v1/services/${id}/stop`);
    await recorder.waitUntil('the instance to offer a start', '/fire/v1/services', offering('start', id));
    await recorder.get('services-stopped', '/fire/v1/services');
    await recorder.get('status-stopped', '/fire/v1/status');
    await recorder.post('service-start', `/fire/v1/services/${id}/start`);
    await recorder.waitUntil('the instance to offer a stop', '/fire/v1/services', offering('stop', id));
    const started = await recorder.get('services-started', '/fire/v1/services');
    await recorder.post('service-restart', `/fire/v1/services/${id}/restart`);
    await recorder.waitUntil('the instance to be up again', '/fire/v1/services', readyAgain(id, started));
    await recorder.get('services-restarted', '/fire/v1/services');
    await recorder.get('logs-restarted', `/fire/v1/services/${id}/logs`);
    // One model, by what the residency offers: unloaded and loaded.
    const residency = await recorder.get('residency', '/fire/v1/residency');
    const model = held(residency).find((one) => one.offers?.includes('unload') === true)?.model;
    if (model === undefined) throw new Error('no model offers an unload');
    await recorder.post('model-unload', `/fire/v1/models/${model}/unload`);
    await recorder.waitUntil('the model to offer a load', '/fire/v1/residency', modelOffering('load', model));
    await recorder.get('residency-unloaded', '/fire/v1/residency');
    await recorder.post('model-load', `/fire/v1/models/${model}/load`);
    await recorder.waitUntil('the model to offer an unload', '/fire/v1/residency', modelOffering('unload', model));
    await recorder.get('residency-loaded', '/fire/v1/residency');
    // A key made, listed and revoked.
    const made = await recorder.post('key', '/fire/v1/keys', { name: 'Made on the dashboard' }, { keyed: true });
    const keyId = field<string>(made.document, 'key_id');
    await recorder.get('keys', '/fire/v1/keys');
    if (keyId !== undefined) {
      await recorder.post('key-revoke', `/fire/v1/keys/${keyId}/revoke`);
      await recorder.get('keys-revoked', '/fire/v1/keys');
    }
    await recorder.get('capabilities', '/fire/v1/capabilities');
    await recorder.get('status-end', '/fire/v1/status');
  },

  /**
   * The settings and sharing on the root `dash-served` leaves (spec F14, D-F14-18, D-F14-19; F17, D-F17-46; F18,
   * D-F18-16): each change and back, Fire's update checked, sharing turned off and on with the preview at each, a
   * send asked for, and the receipts.
   */
  async 'dash-settings'(recorder) {
    const status = (await recorder.get('status', '/fire/v1/status')) as Status;
    await pageLoad(recorder, status);
    await dashboardLoad(recorder, 'board', status);
    const settings = await recorder.get('settings', '/fire/v1/settings');
    await recorder.post('keyless-on', '/fire/v1/settings', { keyless_loopback: true });
    await recorder.get('settings-keyless-on', '/fire/v1/settings');
    await recorder.post('keyless-off', '/fire/v1/settings', { keyless_loopback: false });
    const mode = field<{ value: string }>(settings, 'updates_mode')?.value;
    if (mode !== undefined) {
      await recorder.post('mode-auto-patch', '/fire/v1/settings', { updates_mode: 'auto_patch' });
      await recorder.post('mode-back', '/fire/v1/settings', { updates_mode: mode });
    }
    await recorder.get('settings-end', '/fire/v1/settings');
    // Fire's own update (spec F17, D-F17-46): the document, a check asked for, and the document after it.
    if (status.api_features?.includes('update') === true) {
      await recorder.get('update', '/fire/v1/update');
      await recorder.post('update-check', '/fire/v1/update/check');
      await recorder.waitFor('the check to end', ended('update_check'));
      await recorder.get('status-checked', '/fire/v1/status');
      await recorder.get('update-checked', '/fire/v1/update');
    }
    // Sharing: as it was left, then off, then on, the preview read at each.
    await recorder.get('sharing', '/fire/v1/sharing');
    await recorder.get('sharing-preview', '/fire/v1/sharing/preview');
    await recorder.post('sharing-off', '/fire/v1/sharing', { results: false });
    await recorder.get('sharing-is-off', '/fire/v1/sharing');
    await recorder.get('sharing-preview-off', '/fire/v1/sharing/preview');
    await recorder.post('sharing-on', '/fire/v1/sharing', { results: true });
    await recorder.get('sharing-is-on', '/fire/v1/sharing');
    await recorder.get('sharing-preview-on', '/fire/v1/sharing/preview');
    await recorder.post('sharing-send', '/fire/v1/sharing/send');
    await recorder.waitFor('the send to end', ended('share'));
    await recorder.get('status-sent', '/fire/v1/status');
    await recorder.get('sharing-after-send', '/fire/v1/sharing');
    await recorder.get('sharing-receipts', '/fire/v1/sharing/receipts');
  },
  /**
   * Usage and history on the root `dash-served` leaves (spec F14, D-F14-13, D-F14-14; F18, D-F18-7, D-F18-23), after
   * requests sent to the endpoint by a program on this machine with access without a key turned on: the usage
   * document, and each series of the machine, of each graphics processor the profile names and of the served model,
   * for the last fifteen minutes, the last day and the last thirty days.
   * Access without a key is turned off again at the end.
   */
  async 'dash-usage'(recorder) {
    // Fire counts a request once the minute that holds it has closed. The flow waits for the requests sent before it
    // to be counted, so that the usage it records is theirs and not an empty one.
    await recorder.waitUntil('the minute that holds the requests sent to the endpoint to close', '/fire/v1/usage', (usage) =>
      (field<Doc[]>(usage, 'days') ?? []).some((day) => Number(day['requests']) > 0)
    );
    const status = (await recorder.get('status', '/fire/v1/status')) as Status;
    await pageLoad(recorder, status);
    await dashboardLoad(recorder, 'board', status);
    const profile = await recorder.get('machine', '/fire/v1/machine');
    await recorder.get('usage', '/fire/v1/usage');
    const served = field<{ model: string }[]>(status.endpoint, 'models') ?? [];
    const devices = (field<{ id: string }[]>(profile, 'gpus') ?? []).map((gpu) => gpu.id);
    const ranges: [string, number][] = [
      ['live', 15 * 60_000],
      ['day', 24 * 60 * 60_000],
      ['month', 30 * 24 * 60 * 60_000]
    ];
    const machine = ['cpu.busy_percent', 'memory.available_bytes', 'memory.total_bytes', 'storage.models_free_bytes'];
    // The page's charts draw a line through the last fifteen minutes, and its tests need more than two of the
    // machine's readings there. The sampler reads the machine every ten seconds, and takes no reading while the
    // machine is too busy to be read: the flow waits — recording nothing — until each of the machine's series holds
    // that many, rather than for a length of time.
    const readings = (metric: string): (() => string) => () => {
      const at = Date.now();
      return `/fire/v1/telemetry/series?metric=${metric}&from=${new Date(at - 15 * 60_000).toISOString()}&to=${new Date(at).toISOString()}`;
    };
    for (const metric of machine) {
      await recorder.waitUntil(`${String(LIVE_READINGS)} readings of ${metric} in the last fifteen minutes`, readings(metric), (series) =>
        (field<unknown[]>(series, 'points') ?? []).length >= LIVE_READINGS
      );
    }
    const now = new Date();
    const ofDevice = ['device.utilization_percent', 'device.memory_used_bytes', 'device.memory_total_bytes', 'device.temperature_celsius', 'device.power_watts'];
    const ofModel = ['usage.requests', 'usage.completion_tokens', 'usage.first_byte_ms.p50', 'usage.generation_tps.p50'];
    for (const [range, span] of ranges) {
      const window = `from=${new Date(now.getTime() - span).toISOString()}&to=${now.toISOString()}`;
      for (const metric of machine) await recorder.get(`series-${range}-${metric}`, `/fire/v1/telemetry/series?metric=${metric}&${window}`);
      for (const [index, device] of devices.entries()) {
        for (const metric of ofDevice) await recorder.get(`series-${range}-${metric}-gpu${String(index + 1)}`, `/fire/v1/telemetry/series?metric=${metric}&device=${device}&${window}`);
      }
      for (const [index, one] of served.entries()) {
        for (const metric of ofModel) await recorder.get(`series-${range}-${metric}-${String(index + 1)}`, `/fire/v1/telemetry/series?metric=${metric}&model=${one.model}&${window}`);
      }
    }
    await recorder.post('keyless-off', '/fire/v1/settings', { keyless_loopback: false });
  },
  /**
   * What the dashboard is refused, on the root `dash-usage` leaves (spec F14, D-F14-23): a write refused for each of
   * `conflict`, `not_found` and `bad_request`, as Fire answers them through the forwarder, and a route no Fire serves.
   */
  async 'dash-refusals'(recorder) {
    const status = (await recorder.get('status', '/fire/v1/status')) as Status;
    await pageLoad(recorder, status);
    await dashboardLoad(recorder, 'board', status);
    const services = await recorder.get('services', '/fire/v1/services');
    const id = instances(services)[0]?.service_id;
    if (id === undefined) throw new Error('no engine instance: record dash-served on this root first');
    // `conflict`: a second sync while the first runs.
    await recorder.together('kb-sync', 'kb-sync-again', '/fire/v1/kb/sync');
    await recorder.waitFor('the sync to end', ended('kb_sync'));
    // `not_found`: an instance, a key and a model this Fire does not have, each named in the contract's own shape.
    const unknownService = `svc_${'0'.repeat(26)}`;
    await recorder.post('stop-unknown', `/fire/v1/services/${unknownService}/stop`);
    await recorder.get('logs-unknown', `/fire/v1/services/${unknownService}/logs`);
    await recorder.post('revoke-unknown', `/fire/v1/keys/key_${'0'.repeat(26)}/revoke`);
    await recorder.post('unload-unknown', '/fire/v1/models/model.not-served/unload');
    // `bad_request`: a settings change that names nothing — a body of the route's shape that Fire's own rule refuses.
    await recorder.post('settings-empty', '/fire/v1/settings', {});
    // A route no Fire serves yet: starting a benchmark (D-F14-35).
    await recorder.post('benchmark-start', '/fire/v1/benchmarks', {});
    await recorder.get('status-end', '/fire/v1/status');
  }
};
