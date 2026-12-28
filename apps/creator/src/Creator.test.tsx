// SPDX-License-Identifier: Apache-2.0
import { render } from 'solid-js/web';
import { afterEach, expect, it, vi } from 'vitest';
import { Creator } from './Creator';
import { layout } from './bridge';

const base = 5 * 2 ** 30;
const cap = 16_000_000_000;
const preview = {
  release: { version: 'test', image: { bytes: base }, extras: [
    { id: 'm', kind: 'model', title: 'Tiny', bytes: 123 },
    { id: 'e', kind: 'engine', title: 'Runtime', bytes: 5001 }
  ] },
  cache: '/home/user/cache'
} as const;
const drive = { name: 'Test drive', id: 'test-id', capacity: cap, confirmation: 'ERASE AABBCCDD' };
let dispose: () => void;

function show(fail = false) {
  const calls = vi.fn(async (command: string, _args?: unknown) => {
    switch (command) {
      case 'choose_release':
        if (fail) throw new Error('Signature rejected');
        return preview;
      case 'choose_file': return '/tmp/new.img';
      case 'media': return [drive];
      case 'run_creator': return { data_bytes: 10_000_000_000 };
      default: throw new Error(command);
    }
  });
  vi.stubGlobal('__TAURI_INTERNALS__', { invoke: calls });
  const main = document.createElement('main');
  document.body.appendChild(main);
  dispose = render(() => <Creator />, main);
  return calls;
}
const button = (label: string) => {
  const button = [...document.querySelectorAll('button')].find(el => el.textContent?.trim() === label);
  if (!button) throw new Error('Missing button ' + label);
  return button;
};
const input = (label: string) => {
  const control = [...document.querySelectorAll('label')].find(el => el.textContent?.includes(label))?.querySelector('input');
  if (!control) throw new Error('Missing control ' + label);
  return control;
};
async function press(label: string) {
  button(label).click();
  await new Promise(resolve => setTimeout(resolve, 0));
}

afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

it('rounds each blob and reserves data space', () => {
  expect(layout(base, [], cap).used).toBe(base + 2 ** 20);
  expect(layout(base, [...preview.release.extras], cap).used).toBe(base + 2 ** 21);
  expect(layout(base, [{ ...preview.release.extras[0], bytes: cap }], cap).fits).toBe(false);
});

it('rejects invalid signatures before listing devices', async () => {
  const calls = show(true);
  await press('Open release file…');
  expect(document.querySelector('[role=alert]')?.textContent).toContain('Signature rejected');
  expect(calls).toHaveBeenCalledTimes(1);
});

it('refreshes to a new file without enumerating any physical drive', async () => {
  const calls = show();
  await press('Create a replacement image…');
  expect(calls.mock.calls).toEqual([['choose_release', { imageOnly: true }]]);
  expect(document.querySelector('input[type=radio]')).toBeNull();
  expect(document.body.textContent).toContain('original image and USB stay unchanged');
  expect(button('Review').disabled).toBe(true);
  await press('Save as image file…');
  await press('Review');
  await press('Create image');
  expect(calls).toHaveBeenLastCalledWith('run_creator', {
    output: { kind: 'image', capacity: cap }, extras: [], offline: false
  });
  expect(calls.mock.calls.some(([name]) => name === 'media')).toBe(false);
  expect(document.body.textContent).toContain('before retiring the old one');
});

it('keeps hidden choices in the count and payload while searching and filtering', async () => {
  const calls = show();
  await press('Open release file…');
  await press('Save as image file…');
  const query = document.querySelector<HTMLInputElement>('input[type=search]')!;
  const filter = document.querySelector<HTMLSelectElement>('select[aria-label="Filter optional downloads"]')!;
  const change = (el: HTMLInputElement | HTMLSelectElement, value: string) => {
    el.value = value;
    el.dispatchEvent(new Event(el === filter ? 'change' : 'input', { bubbles: true }));
  };
  input('Tiny').click();
  change(filter, 'engine');
  expect(document.body.textContent).not.toContain('Tiny');
  expect(document.body.textContent).toContain('1 selected · 1 shown');
  change(query, '  RUNTIME ');
  input('Runtime').click();
  change(filter, 'model');
  expect(document.body.textContent).toContain('No matches');
  expect(document.body.textContent).toContain('2 selected · 0 shown');
  change(query, '');
  expect(input('Tiny').checked).toBe(true);
  change(filter, 'selected');
  expect(input('Runtime').checked).toBe(true);
  expect(document.body.textContent).toContain('2 selected · 2 shown');
  change(filter, 'model');
  await press('Review');
  expect(document.body.textContent).toContain('Tiny, Runtime');
  await press('Create image');
  expect(calls).toHaveBeenLastCalledWith('run_creator', {
    output: { kind: 'image', capacity: cap }, extras: ['m', 'e'], offline: false
  });
});

it('passes only the chosen optional ID, offline policy and capacity to the native image writer', async () => {
  const calls = show();
  await press('Open release file…');
  expect(button('Review').disabled).toBe(true);
  await press('Save as image file…');
  input('Tiny').click();
  input('Use local files only').click();
  await press('Review');
  expect(document.body.textContent).toContain('/tmp/new.img');
  await press('Create image');
  expect(calls).toHaveBeenLastCalledWith('run_creator', {
    output: { kind: 'image', capacity: cap }, extras: ['m'], offline: true
  });
  expect(document.body.textContent).toContain('Readback passed');
});

it('requires explicit selection and a fresh exact confirmation on every review', async () => {
  const calls = show();
  await press('Open release file…');
  input('Test drive').click();
  await press('Review');
  const erase = () => button('Erase and write USB…');
  expect(erase().disabled).toBe(true);
  input('backed up').click();
  const field = input('Type ERASE');
  field.value = 'ERASE';
  field.dispatchEvent(new Event('input', { bubbles: true }));
  expect(erase().disabled).toBe(true);
  field.value = drive.confirmation;
  field.dispatchEvent(new Event('input', { bubbles: true }));
  expect(erase().disabled).toBe(false);
  await press('Back');
  await press('Review');
  expect(erase().disabled).toBe(true);
  expect(input('Type ERASE').value).toBe('');
  expect(calls.mock.calls.some(([name]) => name === 'run_creator')).toBe(false);
});
