// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The dashboard over what a real `fire serve` sent (spec F14; A-F14-2, A-F14-4, A-F14-5,
// A-F14-16): its navigation and focus, every page drawn from recorded documents, the parts this
// Fire does not serve saying so without a request, a run drawn by the setup view's components, and
// the structural accessibility rules over every page.

import { describe, expect, it } from 'vitest';

import { board as words, common } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import type { Plan, Review, RunJournal, RunList, RunRecord, Services, Status } from '../shared/api/fire-v1.gen';
import { takeFragment } from '../shared/api/session';
import { Page as SetupPage } from '../setup/Page';
import { RunsSection } from '../setup/sections/Runs';
import { structuralProblems } from '../test/a11y';
import { all, draw, read } from '../test/dom';
import { document as recorded, replay } from '../test/recordings';
import { settled } from '../test/wait';
import { PAGES, type Page } from './board';
import { Dashboard } from './Dashboard';

/** The dashboard over one recorded set, with every address it asked for written down. */
function over(set: string, page?: Page): { root: HTMLElement; seen: string[] } {
  const seen: string[] = [];
  const fetch = replay(set, seen);
  const root = draw(() => <Dashboard fetch={fetch} onSetup={() => undefined} {...(page === undefined ? {} : { page })} />);
  return { root, seen };
}

const button = (root: HTMLElement, text: string): HTMLButtonElement => {
  const found = all(root, 'button').find((one) => one.textContent === text);
  if (found === undefined) throw new Error(`no button says ${text}`);
  return found as HTMLButtonElement;
};

/** The set an older Fire answered: a served configuration, and none of the dashboard's own parts (`fixtures/m5-rerun/NOTE.md`). */
const OLDER = 'm5-rerun';

/** Every route a part reads only where its feature is named, and that the older Fire does not name. */
const NOT_SERVED_ROUTES = ['/fire/v1/usage', '/fire/v1/models', '/fire/v1/benchmarks', '/fire/v1/settings', '/fire/v1/update', '/fire/v1/sharing', '/fire/v1/capabilities'];

/** The version the recorded Fire of `setup-rerun` states: the overview has drawn once it says it. */
const RERUN_VERSION = recorded<Status>('setup-rerun', 'status-done').version;

describe('the navigation (D-F14-2)', () => {
  it('choosing_a_page_moves_focus_to_its_heading', async () => {
    const { root } = over('setup-rerun');
    await settled(() => expect(read(root.querySelector('main'))).toContain(RERUN_VERSION));
    const nav = root.querySelector('nav') as HTMLElement;
    expect(nav.getAttribute('aria-label')).toBe(words.pagesLabel);
    expect(all(nav, 'button').map((one) => one.textContent)).toEqual(PAGES.map((page) => words.pages[page]));
    for (const page of PAGES) {
      button(root, words.pages[page]).click();
      await settled(() => expect(document.activeElement?.id).toBe('page-heading'));
      expect(document.activeElement?.textContent).toBe(words.pages[page]);
      expect(all(nav, '[aria-current="page"]').map((one) => one.textContent)).toEqual([words.pages[page]]);
    }
  });
});

describe('every page, from a recorded Fire that serves a model', () => {
  it('draws each page from its documents, and asks nothing of a part this Fire does not serve (A-F14-5)', async () => {
    // An older Fire: `m5-rerun` is what the Fire of milestone 5 answered, before it served any of the dashboard's
    // own parts. Today's Fire serves them all, so the sets recorded from it cannot show this.
    const { root, seen } = over(OLDER);
    const status = recorded<Status>(OLDER, 'status-done');
    const main = (): string => read(root.querySelector('main'));

    // Overview: the state, the version, the endpoint and its model.
    await settled(() => expect(main()).toContain(status.version));
    await settled(() => expect(main()).toContain(status.endpoint?.base_url ?? 'no endpoint recorded'));
    expect(main()).toContain(status.state);
    expect(main()).toContain(status.endpoint?.models[0]?.model ?? 'no model recorded');
    expect(main()).toContain(words.notServed.alerts);
    expect(main()).toContain(words.notServed.capabilities);

    button(root, words.pages.services).click();
    const services = recorded<Services>(OLDER, 'load.services');
    await settled(() => expect(main()).toContain(services.services[0]?.service_id ?? 'no service recorded'));
    expect(main()).toContain(String(services.services[0]?.pid));
    expect(main()).toContain(words.notServed.services_write);
    expect(main()).toContain(words.notServed.service_logs);

    button(root, words.pages.models).click();
    await settled(() => expect(main()).toContain(words.notServed.models));
    expect(main()).toContain(words.notServed.residency);

    button(root, words.pages.usage).click();
    await settled(() => expect(main()).toContain(words.notServed.usage));
    expect(main()).toContain(words.usage.content);

    button(root, words.pages.benchmarks).click();
    await settled(() => expect(main()).toContain(words.notServed.benchmarks));

    button(root, words.pages.system).click();
    await settled(() => expect(main()).toContain(words.notServed.telemetry_series));

    button(root, words.pages.connect).click();
    await settled(() => expect(main()).toContain(words.notServed.settings));

    button(root, words.pages.settings).click();
    const run = recorded<RunRecord>(OLDER, 'load.run');
    await settled(() => expect(main()).toContain(run.intent ?? 'no intent recorded'));
    expect(main()).toContain(words.notServed.update);
    expect(main()).toContain(words.notServed.sharing);

    for (const route of NOT_SERVED_ROUTES) expect(seen, route).not.toContain(route);
    // The residency is not named by this recording's status, so it was not asked for either.
    expect(seen).not.toContain('/fire/v1/residency');
  });

  it('keeps the structural accessibility rules on every page (A-F14-16)', async () => {
    const { root } = over('setup-rerun');
    await settled(() => expect(read(root.querySelector('main'))).toContain(RERUN_VERSION));
    for (const page of PAGES) {
      button(root, words.pages[page]).click();
      await settled(() => expect(document.activeElement?.id).toBe('page-heading'));
      await settled(() => expect(read(root.querySelector('main'))).not.toContain(common.reading));
      expect(structuralProblems(root), page).toEqual([]);
    }
  });
});

describe('the account an engine runs as (F19 D-F19-71, A-F19-33)', () => {
  it('shows the engines’ account a system root’s server names, and Fire’s own account where it names none', async () => {
    const services = recorded<Services>('setup-rerun', 'load.services');
    const first = services.services[0];
    if (first === undefined) throw new Error('the recording holds no instance');
    // The recorded Fire's answer, as a server of a system root gives it: the same instance, run
    // as the engines' account.
    const plain = replay('setup-rerun');
    const asAccount: Fetch = (input, init) => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
      if (path !== '/fire/v1/services') return plain(input, init);
      const answer: Services = { ...services, services: [{ ...first, account: 'ever-fire' }, ...services.services.slice(1)] };
      return Promise.resolve(new Response(JSON.stringify(answer), { status: 200, headers: { 'content-type': 'application/json' } }));
    };
    const root = draw(() => <Dashboard fetch={asAccount} page="services" onSetup={() => undefined} />);
    const main = (within: HTMLElement): string => read(within.querySelector('main'));
    await settled(() => expect(main(root)).toContain('ever-fire'));
    expect(main(root)).toContain(words.services.runsAs);
    expect(main(root)).not.toContain(words.services.ownAccount);
    // The recorded Fire itself, at user scope: its running instance is Fire's own account's.
    const own = over('setup-rerun', 'services').root;
    await settled(() => expect(main(own)).toContain(words.services.ownAccount));
  });
});

describe('runs (D-F14-16)', () => {
  it('the_runs_list_is_drawn_in_the_document_s_order, and the newest opens', async () => {
    const { root } = over('edge-planned', 'runs');
    const list = recorded<RunList>('edge-planned', 'runs');
    await settled(() => expect(all(root, 'ol.runs > li').length).toBe(list.runs.length));
    const drawn = all(root, 'ol.runs .run-id').map((one) => one.textContent);
    expect(drawn).toEqual(list.runs.map((run) => run.run_id));
    button(root, words.runs.newest).click();
    const newest = list.runs.at(-1)?.run_id ?? '';
    await settled(() => expect(root.querySelector('ol.runs button[aria-pressed="true"] .run-id')?.textContent).toBe(newest));
  });

  it('a_run_reads_the_same_in_both_areas', async () => {
    const { root } = over('edge-planned', 'runs');
    const list = recorded<RunList>('edge-planned', 'runs');
    const first = list.runs[0]?.run_id ?? '';
    await settled(() => expect(all(root, 'ol.runs > li').length).toBe(list.runs.length));
    (root.querySelector('ol.runs button') as HTMLButtonElement).click();
    await settled(() => expect(read(root.querySelector('#plan'))).toContain(recorded<RunRecord>('edge-planned', 'run-1').state));
    await settled(() => expect(read(root.querySelector('#plan'))).not.toContain(common.reading));
    // The same run, drawn by the setup view's own component from the same recorded documents.
    const alone = draw(() => (
      <RunsSection
        runs={{ kind: 'document', document: list }}
        openRun={first}
        onOpen={() => undefined}
        run={{ kind: 'document', document: recorded<RunRecord>('edge-planned', 'run-1') }}
        plan={{ kind: 'document', document: recorded<Plan>('edge-planned', 'run-1.plan') }}
        review={{ kind: 'document', document: recorded<Review>('edge-planned', 'run-1.review') }}
        journal={{ kind: 'document', document: recorded<RunJournal>('edge-planned', 'run-1.journal') }}
      />
    ));
    expect(read(root.querySelector('#plan'))).toBe(read(alone.querySelector('#plan')));
  });

  it('undo_is_offered_for_exactly_the_runs_marked_may_undo', async () => {
    const { root } = over('setup-undo', 'runs');
    const undo = recorded<{ runs: { run_id: string; may_undo: boolean }[] }>('setup-undo', 'load.undo');
    const may = undo.runs.filter((run) => run.may_undo).map((run) => run.run_id);
    await settled(() => expect(read(root)).toContain(may[0] ?? 'no run may be undone in this recording'));
    expect(all(root, 'button').filter((one) => one.textContent === common.reading).length).toBe(0);
  });
});

describe('the session with the dashboard mounted (A-F13-21)', () => {
  const LAUNCH = 'lch0123456789abcdefABCDEF_-0123456789abcdefABCDEF';
  const SESSION = 'ses9876543210fedcbaFEDCBA_-9876543210fedcbaFEDCBA';

  it('presents its launch token first, then reads everything with its session, and shows neither', async () => {
    window.history.replaceState(null, '', '/#launch=' + LAUNCH);
    takeFragment(window);
    const sent: { path: string; authorization: string | undefined }[] = [];
    const recordedFetch = replay('setup-rerun');
    const fetching = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
      sent.push({ path, authorization: ((init?.headers ?? {}) as Record<string, string>)['authorization'] });
      if (path === '/fire/v1/sessions') {
        return Promise.resolve(new Response(JSON.stringify({ session_token: SESSION, expires_in_s: 43_200 }), { status: 201, headers: { 'content-type': 'application/json' } }));
      }
      return recordedFetch(input, init);
    };
    const root = draw(() => <SetupPage fetch={fetching as typeof fetch} />);
    await settled(() => expect(root.querySelector('h1')?.textContent).toBe(words.title));
    await settled(() => expect(sent.some((one) => one.path === '/fire/v1/kb')).toBe(true));
    expect(sent[0]).toEqual({ path: '/fire/v1/sessions', authorization: `Bearer ${LAUNCH}` });
    expect(sent.slice(1).every((one) => one.authorization === `Bearer ${SESSION}`)).toBe(true);
    expect(root.textContent).not.toContain(SESSION);
    expect(root.textContent).not.toContain(LAUNCH);
    expect(window.location.hash).toBe('');
    window.history.replaceState(null, '', '/');
  });
});
