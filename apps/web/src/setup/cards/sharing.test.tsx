// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// Sharing benchmark results on setup's welcome (spec F18, D-F18-10; F13, AR-F13-40, D-F13-97), over
// what a real `fire serve` sent in `dash-settings`: the switch is drawn as the server states it, with
// its own sentence; starting records the choice the person saw, once, and only then starts; a Fire
// that does not serve sharing says it shares nothing.

import type { JSX } from 'solid-js';
import { describe, expect, it } from 'vitest';

import { words } from '../../i18n/locale';
import { post, type Outcome } from '../../shared/api/client';
import type { SharePreview, SharingStatus } from '../../shared/api/fire-v1.gen';
import { all, draw, read } from '../../test/dom';
import { document as recorded, response } from '../../test/recordings';
import { settled } from '../../test/wait';
import { FireProvider, type Fire } from '../fire';
import { WelcomeCard } from './Welcome';

const SET = 'dash-settings';
/** Never chosen: on by default, nothing sent until someone has seen the switch. */
const unseen = recorded<SharingStatus>(SET, 'board.sharing');
/** Chosen on, from the page. */
const chosenOn = recorded<SharingStatus>(SET, 'sharing-is-on');
const preview = recorded<SharePreview>(SET, 'board.sharing-preview');

interface Sent {
  route: string;
  body: unknown;
}

function standIn(answer: Outcome<unknown> = { kind: 'document', document: recorded<SharingStatus>(SET, 'sharing-on') }): { fire: Fire; sent: Sent[] } {
  const sent: Sent[] = [];
  const fire: Fire = {
    read: (route) => Promise.resolve((route === '/fire/v1/sharing/preview' ? { kind: 'document', document: preview } : { kind: 'unexpected', status: 404 }) as never),
    send: (route, _parameters, body) => {
      sent.push({ route, body });
      return Promise.resolve(answer as never);
    },
    serves: (feature) => feature === 'sharing' || feature === 'kb_sync',
    reading: () => 1
  };
  return { fire, sent };
}

const inFire = (fire: Fire, view: () => JSX.Element): HTMLElement => draw(() => <FireProvider value={fire}>{view()}</FireProvider>);
const doc = <T,>(document: T): Outcome<T> => ({ kind: 'document', document });
const start = (root: HTMLElement): HTMLButtonElement => all(root, 'button').find((one) => read(one) === words.welcome.start) as HTMLButtonElement;
const box = (root: HTMLElement): HTMLInputElement => root.querySelector('#welcome-share') as HTMLInputElement;

describe('the welcome where sharing is served (AR-F13-40)', () => {
  it('draws the switch as the server states it, with its own sentence, and says what leaves the machine', () => {
    const { fire } = standIn();
    const root = inFire(fire, () => <WelcomeCard onStart={() => undefined} starting={false} servesSharing sharing={doc(unseen)} />);
    const text = read(root);
    expect(text).toContain(unseen.what);
    expect(text).toContain(words.welcome.leavesSharing.split('"')[0] ?? '');
    expect(text).not.toContain(words.welcome.shares);
    expect(box(root).checked).toBe(unseen.results);
    expect(read(root.querySelector('label[for="welcome-share"]'))).toBe(words.welcome.share);
    // The legend names the group the box is in.
    expect(read(root.querySelector('fieldset legend'))).toBe(words.sharing.heading);
  });

  it('starting records the choice the person saw, and only then starts', async () => {
    const { fire, sent } = standIn();
    const started: string[] = [];
    const root = inFire(fire, () => <WelcomeCard onStart={() => started.push('start')} starting={false} servesSharing sharing={doc(unseen)} />);
    start(root).click();
    await settled(() => expect(started).toEqual(['start']));
    expect(sent).toEqual([{ route: '/fire/v1/sharing', body: { results: true } }]);
  });

  it('a box unticked is sent as off', async () => {
    const { fire, sent } = standIn({ kind: 'document', document: recorded<SharingStatus>(SET, 'sharing-off') });
    const started: string[] = [];
    const root = inFire(fire, () => <WelcomeCard onStart={() => started.push('start')} starting={false} servesSharing sharing={doc(unseen)} />);
    box(root).click();
    start(root).click();
    await settled(() => expect(started).toEqual(['start']));
    expect(sent).toEqual([{ route: '/fire/v1/sharing', body: { results: false } }]);
  });

  it('a choice already recorded is not sent again', async () => {
    const { fire, sent } = standIn();
    const started: string[] = [];
    const root = inFire(fire, () => <WelcomeCard onStart={() => started.push('start')} starting={false} servesSharing sharing={doc(chosenOn)} />);
    start(root).click();
    await settled(() => expect(started).toEqual(['start']));
    expect(sent).toEqual([]);
  });

  it('a choice Fire did not take does not start, and says why', async () => {
    // A recorded refusal of a command: the root held by another Fire command.
    const refused = await post('/fire/v1/sharing', {}, { results: true }, { fetch: () => Promise.resolve(response('setup-refusals', 'plan-locked')) });
    const { fire, sent } = standIn(refused);
    const started: string[] = [];
    const root = inFire(fire, () => <WelcomeCard onStart={() => started.push('start')} starting={false} servesSharing sharing={doc(unseen)} />);
    start(root).click();
    await settled(() => expect(sent).toHaveLength(1));
    const said = recorded<{ error: { message: string } }>('setup-refusals', 'plan-locked').error.message;
    await settled(() => expect(read(root)).toContain(said));
    expect(started).toEqual([]);
  });

  it('the next payload opens as the server sent it', async () => {
    const { fire } = standIn();
    const root = inFire(fire, () => <WelcomeCard onStart={() => undefined} starting={false} servesSharing sharing={doc(unseen)} />);
    const details = root.querySelector('fieldset details') as HTMLDetailsElement;
    details.open = true;
    details.dispatchEvent(new Event('toggle'));
    await settled(() => expect(read(details)).toContain(words.sharing.previewSays));
    for (const envelope of preview.envelopes) expect(all(details, 'pre').map((one) => one.textContent)).toContain(envelope.body);
    for (const record of preview.not_shared) expect(read(details)).toContain(record.record_id);
  });
});

describe('a Fire that does not serve sharing', () => {
  it('says it shares nothing, and draws no switch', () => {
    const { fire } = standIn();
    const root = inFire(fire, () => <WelcomeCard onStart={() => undefined} starting={false} servesSharing={false} sharing={undefined} />);
    expect(read(root)).toContain(words.welcome.shares);
    expect(box(root)).toBeNull();
  });
});
