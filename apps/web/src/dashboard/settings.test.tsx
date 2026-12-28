// SPDX-License-Identifier: Apache-2.0
// @vitest-environment happy-dom

// Settings' sharing and Fire's own update (spec F14, D-F14-18, D-F14-19; A-F14-13; F18, D-F18-14,
// D-F18-16; F17, D-F17-46), over what a real `fire serve` sent in `dash-settings`: the switch is the
// part's first control and says what it does each way; turning sharing on is confirmed and off is
// not; the preview and the receipts are drawn as the documents state them; the update document is
// drawn with "Check now" where it is offered and "Install" only where it is.

import { describe, expect, it } from 'vitest';

import { board, words } from '../i18n/locale';
import type { Fetch } from '../shared/api/client';
import type { Receipts, SharePreview, SharingStatus, UpdateStatus } from '../shared/api/fire-v1.gen';
import { all, draw, read } from '../test/dom';
import { document as recorded, replay, response } from '../test/recordings';
import { settled } from '../test/wait';
import { Dashboard } from './Dashboard';

const SET = 'dash-settings';
const s = words.sharing;

interface Posted {
  path: string;
  body: unknown;
}

/**
 * The recorded Fire, as it stood at each point of the set: a read gets the document recorded at the
 * state the page's commands have brought it to, and a command gets the answer that was recorded for
 * it. Every other read gets the first answer recorded for its address.
 */
function recordedFire(): { fetch: Fetch; posted: Posted[] } {
  const posted: Posted[] = [];
  const plain = replay(SET);
  let sharing = 'board.sharing';
  let preview = 'board.sharing-preview';
  let update = 'update';
  const fetch: Fetch = (input, init) => {
    const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
    if (init?.method === 'POST') {
      const body: unknown = typeof init.body === 'string' ? JSON.parse(init.body) : null;
      posted.push({ path, body });
      if (path === '/fire/v1/sharing') {
        const on = (body as { results: boolean }).results;
        sharing = on ? 'sharing-is-on' : 'sharing-is-off';
        preview = on ? 'sharing-preview-on' : 'sharing-preview-off';
        return Promise.resolve(response(SET, on ? 'sharing-on' : 'sharing-off'));
      }
      if (path === '/fire/v1/update/check') {
        update = 'update-checked';
        return Promise.resolve(response(SET, 'update-check'));
      }
      return Promise.reject(new Error(`the set ${SET} holds no answer to POST ${path}`));
    }
    if (path === '/fire/v1/sharing') return Promise.resolve(response(SET, sharing));
    if (path === '/fire/v1/sharing/preview') return Promise.resolve(response(SET, preview));
    if (path === '/fire/v1/update') return Promise.resolve(response(SET, update));
    return plain(input, init);
  };
  return { fetch, posted };
}

const part = (root: HTMLElement): HTMLElement => root.querySelector('#settings-sharing') as HTMLElement;
const buttons = (within: HTMLElement): HTMLButtonElement[] => all(within, 'button') as HTMLButtonElement[];
/** The buttons on the page itself, not those of a dialog that is closed. */
const controls = (within: HTMLElement): HTMLButtonElement[] => buttons(within).filter((one) => one.closest('dialog') === null);
const named = (within: HTMLElement, text: string): HTMLButtonElement | undefined => controls(within).find((one) => read(one) === text);

describe('sharing on the settings page (D-F14-19)', () => {
  it('the switch is the first control of the part and says what it does each way', async () => {
    const { fetch } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="settings" onSetup={() => undefined} />);
    const unseen = recorded<SharingStatus>(SET, 'board.sharing');
    await settled(() => expect(read(part(root))).toContain(unseen.what));
    // Never chosen, on by default: "Keep sharing on" first, then "Turn sharing off", each with its sentence.
    expect(controls(part(root)).map((one) => read(one)).slice(0, 2)).toEqual([s.keepOn, s.turnOff]);
    expect(read(part(root))).toContain(s.onSays);
    expect(read(part(root))).toContain(s.offSays);
    expect(read(part(root))).toContain(s.on);
    expect(read(part(root))).toContain(s.notChosen);
  });

  it('turning_sharing_on_is_confirmed_and_off_is_not', async () => {
    const { fetch, posted } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="settings" onSetup={() => undefined} />);
    await settled(() => expect(named(part(root), s.turnOff)).toBeDefined());
    named(part(root), s.turnOff)?.click();
    await settled(() => expect(posted).toEqual([{ path: '/fire/v1/sharing', body: { results: false } }]));
    // Read again: off, chosen from the page, and "Turn sharing on" offered.
    const off = recorded<SharingStatus>(SET, 'sharing-is-off');
    await settled(() => expect(read(part(root))).toContain(s.off));
    expect(off.offers).toEqual(['on']);
    const on = named(part(root), s.turnOn);
    expect(on).toBeDefined();
    on?.click();
    // A dialog, and nothing sent until it is confirmed.
    const dialog = part(root).querySelector('dialog') as HTMLDialogElement;
    await settled(() => expect(dialog.open || dialog.hasAttribute('open')).toBe(true));
    expect(posted).toHaveLength(1);
    expect(read(dialog)).toContain(s.onSays);
    const confirm = buttons(dialog).find((one) => one.dataset['act'] !== 'cancel' && read(one) === s.turnOn);
    confirm?.click();
    await settled(() => expect(posted).toEqual([{ path: '/fire/v1/sharing', body: { results: false } }, { path: '/fire/v1/sharing', body: { results: true } }]));
    await settled(() => expect(read(part(root))).toContain(s.on));
  });

  it('the_preview_is_the_recorded_bytes_character_for_character', async () => {
    const { fetch } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="settings" onSetup={() => undefined} />);
    const preview = recorded<SharePreview>(SET, 'board.sharing-preview');
    await settled(() => expect(read(part(root))).toContain(s.previewSays));
    // Each envelope's body is the text of its own block, exactly; each record held back is drawn with its code.
    const blocks = all(part(root), 'pre.payload').map((one) => one.textContent);
    expect(blocks).toEqual(preview.envelopes.map((envelope) => envelope.body));
    if (preview.envelopes.length === 0) expect(read(part(root))).toContain(s.nothingQueued);
    expect(preview.not_shared.length).toBeGreaterThan(0);
    for (const record of preview.not_shared) {
      expect(read(part(root))).toContain(record.record_id);
      expect(read(part(root))).toContain(record.code);
    }
  });

  it('the_receipts_are_drawn_in_order', async () => {
    const { fetch } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="settings" onSetup={() => undefined} />);
    const receipts = recorded<Receipts>(SET, 'board.sharing-receipts');
    await settled(() => expect(read(part(root))).toContain(s.receiptsHeading));
    const drawn = all(part(root), 'ol li').map((one) => read(one));
    expect(drawn).toHaveLength(receipts.receipts.length);
    receipts.receipts.forEach((receipt, index) => expect(drawn[index]).toContain(receipt.body_sha256));
    if (receipts.receipts.length === 0) expect(read(part(root))).toContain(s.noReceipts);
  });
});

describe("Fire's own update on the settings page (D-F14-18)", () => {
  it('draws the update document, offers "Check now" where it is offered, and sends it', async () => {
    const { fetch, posted } = recordedFire();
    const root = draw(() => <Dashboard fetch={fetch} page="settings" onSetup={() => undefined} />);
    const update = recorded<UpdateStatus>(SET, 'update');
    const fire = root.querySelector('#settings-fire') as HTMLElement;
    await settled(() => expect(read(fire)).toContain(update.running.version));
    expect(read(fire)).toContain(update.mode);
    expect(named(fire, board.settings.installTrigger)).toBeUndefined();
    expect(update.offers).toContain('check');
    named(fire, board.settings.checkNow)?.click();
    await settled(() => expect(posted).toEqual([{ path: '/fire/v1/update/check', body: null }]));
  });
});
