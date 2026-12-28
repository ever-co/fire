// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// The page and its session, whole (spec F13, D-F13-32, A-F13-21): opened with a launch token it
// reads everything with its session; reloaded, or opened with a token that was spent, or told
// `401` later, it shows how to open it again and asks for nothing more.

import { afterEach, describe, expect, it } from 'vitest';

import { words } from '../i18n/locale';
import { takeFragment } from '../shared/api/session';
import { draw, read } from '../test/dom';
import { replay } from '../test/recordings';
import { settled } from '../test/wait';
import { Page } from './Page';

const LAUNCH = 'lch0123456789abcdefABCDEF_-0123456789abcdefABCDEF';
const SESSION = 'ses9876543210fedcbaFEDCBA_-9876543210fedcbaFEDCBA';

const unauthorised = (): Response =>
  new Response(JSON.stringify({ error: { code: 'unauthorised', exit_code: 41, message: 'A token is needed.' } }), {
    status: 401,
    headers: { 'content-type': 'application/json' }
  });

interface Sent {
  path: string;
  method: string;
  authorization: string | undefined;
}

/** Fire, answering the session route itself and every other route from a recorded set or with `401`. */
function fire(options: { session: 'opens' | 'spent'; rest: 'recorded' | 'unauthorised' }): { fetch: typeof fetch; sent: Sent[] } {
  const sent: Sent[] = [];
  const recorded = replay('edge-synced');
  const fetching = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
    const headers = (init?.headers ?? {}) as Record<string, string>;
    sent.push({ path, method: init?.method ?? 'GET', authorization: headers['authorization'] });
    if (path === '/fire/v1/sessions') {
      return Promise.resolve(
        options.session === 'opens'
          ? new Response(JSON.stringify({ session_token: SESSION, expires_in_s: 43_200 }), { status: 201, headers: { 'content-type': 'application/json' } })
          : unauthorised()
      );
    }
    return options.rest === 'recorded' ? recorded(input, init) : Promise.resolve(unauthorised());
  };
  return { fetch: fetching as typeof fetch, sent };
}

afterEach(() => {
  window.history.replaceState(null, '', '/');
});

describe('the page opened from Fire', () => {
  it('presents its launch token first, then reads everything with its session', async () => {
    window.history.replaceState(null, '', '/#launch=' + LAUNCH);
    takeFragment(window);
    const fake = fire({ session: 'opens', rest: 'recorded' });
    const root = draw(() => <Page fetch={fake.fetch} />);
    await settled(() => expect(read(root)).toContain(words.page.title));
    await settled(() => expect(fake.sent.some((one) => one.path === '/fire/v1/kb')).toBe(true));
    expect(fake.sent[0]).toEqual({ path: '/fire/v1/sessions', method: 'POST', authorization: `Bearer ${LAUNCH}` });
    expect(fake.sent[1]?.path).toBe('/fire/v1/status');
    expect(fake.sent.slice(1).every((one) => one.authorization === `Bearer ${SESSION}`)).toBe(true);
    expect(root.textContent).not.toContain(SESSION);
  });
});

describe('the page with no session', () => {
  it('reloaded, makes the one request that failed and says how to open it again', async () => {
    takeFragment(window);
    const fake = fire({ session: 'opens', rest: 'unauthorised' });
    const root = draw(() => <Page fetch={fake.fetch} />);
    await settled(() => expect(root.querySelector('h1')?.textContent).toBe(words.noSession.heading));
    const text = read(root);
    expect(text).toContain(words.noSession.why.none);
    expect(text).toContain('fire open');
    expect(text).toContain('fire serve --open');
    expect(fake.sent).toEqual([{ path: '/fire/v1/status', method: 'GET', authorization: undefined }]);
  });

  it('opened with a token that was spent or ran out, presents it once and asks for nothing else', async () => {
    window.history.replaceState(null, '', '/#launch=' + LAUNCH);
    takeFragment(window);
    const fake = fire({ session: 'spent', rest: 'recorded' });
    const root = draw(() => <Page fetch={fake.fetch} />);
    await settled(() => expect(read(root)).toContain(words.noSession.why.refused));
    expect(fake.sent.map((one) => `${one.method} ${one.path}`)).toEqual(['POST /fire/v1/sessions']);
    expect(root.querySelectorAll('h1').length).toBe(1);
  });
});
