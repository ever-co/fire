// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The shell's own pages (spec F16, D-F16-9, D-F16-22, A-F16-6, A-F16-15): each state drawn from the
// catalogue's words with the commands it may ask and no other, no remote resource, the content
// policy of the program's configuration, and the structural rules of F13's accessibility tests.

import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { render } from 'solid-js/web';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { words } from './i18n/en-GB';
import { Page } from './Pages';
import { bootstrap, COMMANDS, type Shown } from './shell';

const HERE = dirname(fileURLToPath(import.meta.url));
const UI = resolve(HERE, '..');
const SHELL = resolve(UI, '../shell');

const disposers: (() => void)[] = [];
afterEach(() => {
  for (const dispose of disposers.splice(0)) dispose();
  document.body.replaceChildren();
  delete (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  delete (globalThis as { __everFireShell?: unknown }).__everFireShell;
});

function draw(shown: Shown | undefined): HTMLElement {
  const root = document.createElement('div');
  document.body.append(root);
  disposers.push(render(() => <Page shown={shown} />, root));
  return root;
}

const text = (root: HTMLElement): string => (root.textContent ?? '').replace(/\s+/g, ' ');

/** The structural rules every page keeps: one `h1`, one `main`, every control named. */
function structural(root: HTMLElement): string[] {
  const problems: string[] = [];
  if (root.querySelectorAll('h1').length !== 1) problems.push('not one h1');
  if (root.querySelectorAll('main').length !== 1) problems.push('not one main');
  for (const control of root.querySelectorAll('button, a[href], input')) {
    if ((control.textContent ?? '').trim() === '' && control.getAttribute('aria-label') === null) problems.push('a control with no name');
  }
  for (const element of root.querySelectorAll('[tabindex]')) {
    if (Number(element.getAttribute('tabindex')) > 0) problems.push('a positive tabindex');
  }
  return problems;
}

const STATES: { shown: Shown; heading: string; buttons: string[] }[] = [
  { shown: { page: 'not-set-up', child: false }, heading: words.notSetUp.heading, buttons: [words.notSetUp.button, words.openInBrowser] },
  { shown: { page: 'stopped', child: false }, heading: words.stopped.heading, buttons: [words.stopped.button] },
  { shown: { page: 'not-answering', retry_in_s: 5 }, heading: words.notAnswering.heading, buttons: [words.tryAgain, words.openInBrowser] },
  {
    shown: { page: 'problem', state: 'STATE_NEWER', fire: { message: 'the state root was written by a newer Fire', code: 'state_unsupported', exit_code: 5 } },
    heading: words.problem.heading,
    buttons: [words.tryAgain]
  },
  { shown: { page: 'about', about: { shell: '0.1.0', fire: 'fire 0.1.0 (abc, edge)', older: true } }, heading: words.about.heading, buttons: [] }
];

describe("the shell's pages", () => {
  it('each_page_renders_its_state_from_the_shell_s_words', () => {
    for (const one of STATES) {
      const root = draw(one.shown);
      expect(root.querySelector('h1')?.textContent).toBe(one.heading);
      expect([...root.querySelectorAll('button')].map((button) => button.textContent)).toEqual(one.buttons);
      expect(structural(root), one.shown.page).toEqual([]);
    }
    const problem = draw(STATES[3]?.shown);
    expect(text(problem)).toContain('the state root was written by a newer Fire');
    expect(text(problem)).toContain('state_unsupported');
    expect(text(problem)).toContain(words.problem.states.STATE_NEWER.replaceAll('`', ''));
    const unknown = draw({ page: 'problem', state: 'SOMETHING_NEW', fire: null });
    expect(text(unknown)).toContain(words.problem.unknown);
    const about = draw(STATES[4]?.shown);
    expect(text(about)).toContain(words.about.older);
    expect(text(about)).toContain(words.about.warranty);
    expect(text(about)).toContain(words.about.trademark);
    expect(text(draw({ page: 'not-answering', retry_in_s: 1 }))).toContain(words.notAnswering.again(1));
    // Before the program replies, the page says it waits.
    expect(text(draw(undefined))).toContain(words.waiting);
  });

  it('asks the program for its commands by name, with no argument', async () => {
    const invoke = vi.fn(() => Promise.resolve(undefined));
    (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const root = draw({ page: 'not-set-up', child: false });
    for (const button of root.querySelectorAll('button')) (button as HTMLButtonElement).click();
    await Promise.resolve();
    expect(invoke.mock.calls).toEqual([['set_up_fire'], ['open_in_browser']]);
    expect(COMMANDS).toEqual([
      'set_up_fire', 'start_fire', 'try_again', 'open_in_browser', 'about', 'initial_state',
      'live_status', 'live_connect', 'live_offline', 'live_continue'
    ]);
  });

  it('recovers the Live welcome on first load and reload without a native push', async () => {
    const invoke = vi.fn(async (command: string) => command === 'initial_state'
      ? { page: 'live' } : { network: 'unknown', space: null, extras: null, partials: null });
    (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    for (let load = 0; load < 2; load++) {
      const seen = vi.fn(draw);
      await bootstrap(seen);
      expect(seen).toHaveBeenCalledWith({ page: 'live' });
      expect(seen.mock.results[0]?.value.querySelector('h1')?.textContent).toBe(words.live.title);
    }
    expect(invoke.mock.calls).toEqual([['initial_state'], ['live_status'], ['initial_state'], ['live_status']]);
  });

  it('ignores a delayed welcome after a newer native push', async () => {
    let finish!: (value: Shown) => void;
    const invoke = vi.fn(() => new Promise<Shown>(resolve => { finish = resolve; }));
    const host = globalThis as { __TAURI_INTERNALS__?: unknown; __everFireShell?: { show(value: Shown): void } };
    host.__TAURI_INTERNALS__ = { invoke };
    const seen = vi.fn();
    const started = bootstrap(seen);
    host.__everFireShell!.show({ page: 'stopped', child: true });
    finish({ page: 'live' });
    await started;
    expect(seen.mock.calls).toEqual([[{ page: 'stopped', child: true }]]);
  });

  it('leaves navigation to Fire alone when the shell is already connected', async () => {
    (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: async () => null };
    const seen = vi.fn();
    await bootstrap(seen);
    expect(seen).not.toHaveBeenCalled();
  });

  it('recovers after a missing reply without waiting indefinitely', async () => {
    vi.useFakeTimers();
    try {
      const invoke = vi.fn().mockImplementationOnce(() => new Promise(() => {}))
        .mockResolvedValueOnce({ page: 'live' });
      (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
      const seen = vi.fn();
      const started = bootstrap(seen);
      await vi.advanceTimersByTimeAsync(3100);
      await started;
      expect(seen.mock.calls).toEqual([[{ page: 'live' }]]);
    } finally {
      vi.useRealTimers();
    }
  });

  it('shows local boot measurements without starting Fire or changing the network', async () => {
    const snapshot = { network: 'disconnected', space: [524288000, 12 * 2 ** 30], extras: 2, partials: 1 };
    const invoke = vi.fn(async (command: string) => command === 'live_connect'
      ? { ...snapshot, network: 'connected' } : snapshot);
    (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const root = draw({ page: 'live' });
    await vi.waitFor(() => expect(text(root)).toContain('500 MiB free of 12.0 GiB'));
    expect(structural(root)).toEqual([]);
    expect(text(root)).toContain(words.live.low);
    expect(text(root)).toContain(words.live.partial(1));
    expect(text(root)).toContain(words.live.extra(2));
    expect(invoke.mock.calls).toEqual([['live_status']]);
    root.querySelector('button')?.click();
    await vi.waitFor(() => expect(text(root)).toContain(words.live.online));
    const button = [...root.querySelectorAll('button')].find(el => el.textContent === words.live.online);
    button?.click();
    expect(invoke.mock.calls).toEqual([['live_status'], ['live_connect'], ['live_continue']]);
  });

  it('keeps the first boot choices available on a refused network change', async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === 'live_offline') throw 'offline_denied';
      return { network: 'unknown', space: null, extras: null, partials: null };
    });
    (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };
    const root = draw({ page: 'live' });
    await vi.waitFor(() => expect(text(root)).toContain(words.live.unavailable));
    expect(root.querySelector('progress')).toBeNull();
    root.querySelector<HTMLButtonElement>('button.primary')?.click();
    await vi.waitFor(() => expect(root.querySelector('[role=alert]')?.textContent).toBe(words.live.errors.offline_denied));
    expect(invoke.mock.calls).toEqual([['live_status'], ['live_offline'], ['live_status']]);
    expect(text(root)).toContain(words.live.unchanged);
  });
});

describe("the pages' sources and the program's configuration", () => {
  const sources = readdirSync(HERE, { recursive: true, withFileTypes: false })
    .map(String)
    .filter((name) => /\.(tsx?|css)$/.test(name) && !/\.test\.tsx?$/.test(name))
    .map((name) => ({ name, text: readFileSync(join(HERE, name), 'utf8') }));

  it('no_remote_resource_and_the_policy_is_set', () => {
    for (const source of sources) expect(/https?:\/\//.test(source.text), source.name).toBe(false);
    const page = readFileSync(join(UI, 'index.html'), 'utf8');
    expect(/https?:\/\/|\/\/[a-z]/i.test(page.replace('<!doctype html>', ''))).toBe(false);
    const configuration = JSON.parse(readFileSync(join(SHELL, 'tauri.conf.json'), 'utf8')) as {
      app: { withGlobalTauri?: boolean; security: { csp: string; capabilities: string[] } };
    };
    expect(configuration.app.withGlobalTauri).toBe(false);
    expect(configuration.app.security.csp).toBe(
      "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src ipc: http://ipc.localhost; base-uri 'none'; form-action 'none'"
    );
    expect(configuration.app.security.capabilities).toEqual(['shell-pages']);
  });

  it('the_capabilities_grant_fire_s_origin_nothing_and_the_pages_only_fixed_commands_without_arguments', () => {
    const capabilities = readdirSync(join(SHELL, 'capabilities')).map((name) => JSON.parse(readFileSync(join(SHELL, 'capabilities', name), 'utf8')) as Record<string, unknown>);
    expect(capabilities).toHaveLength(1);
    const only = capabilities[0] ?? {};
    expect(only['identifier']).toBe('shell-pages');
    expect(only['windows']).toEqual(['main']);
    // No remote address is named: Fire's origin, or any other, is granted nothing.
    expect(only['remote']).toBeUndefined();
    expect(JSON.stringify(only)).not.toMatch(/127\.0\.0\.1|localhost:|https?:/);
    expect(only['permissions']).toEqual(COMMANDS.map((command) => `allow-${command.replaceAll('_', '-')}`));
    // The program's commands take no argument.
    const program = readFileSync(join(SHELL, 'src/commands.rs'), 'utf8');
    for (const command of COMMANDS) {
      const signature = new RegExp(`fn ${command}\\(([^)]*)\\)`).exec(program)?.[1] ?? 'missing';
      expect(signature.split(',').map((one) => one.trim().split(':')[1]?.trim() ?? '').filter((type) => type !== '' && !/^(AppHandle|State<|tauri::)/.test(type)), command).toEqual([]);
    }
  });

  it('keeps every sentence in the catalogue', () => {
    const prose = /^\s*(?:<[a-z0-9]+[^>]*>)?\s*[A-Z][a-z]+ [a-z]+[^<>{}=;()]*(?:<\/[a-z0-9]+>)?\s*$/;
    for (const source of sources.filter((one) => one.name.endsWith('.tsx'))) {
      const lines = source.text.split('\n').filter((line) => prose.test(line) && !/^\s*(\/\/|\*|\/\*)/.test(line));
      expect(lines, source.name).toEqual([]);
    }
  });
});
