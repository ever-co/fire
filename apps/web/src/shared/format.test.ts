// SPDX-License-Identifier: Apache-2.0
// Numbers with their units (spec F13, D-F13-16): a size reads as `fire plan` prints it.

import { describe, expect, it } from 'vitest';

import { count, figure, moment, short, size } from './format';

describe('a size', () => {
  it('reads in gibibytes to two places, as the command prints it', () => {
    // The figures of crates/fire-estimate's own test, and the file of the recorded plan.
    expect(size(1_073_741_824)).toBe('1.00 GiB');
    expect(size(1_610_612_736)).toBe('1.50 GiB');
    expect(size(5_680_522_464)).toBe('5.29 GiB');
    expect(size(3_221_225_472)).toBe('3.00 GiB');
    expect(size(107_374_182)).toBe('0.10 GiB');
  });

  it('reads in a smaller unit where gibibytes would round to nought, and never as a bare number', () => {
    expect(size(0)).toBe('0 bytes');
    expect(size(512)).toBe('512 bytes');
    expect(size(262_144)).toBe('256.00 KiB');
    expect(size(3 * 1024 * 1024)).toBe('3.00 MiB');
  });
});

describe('a figure', () => {
  it('is rounded on purpose: one place, or two digits when it is small', () => {
    expect(figure(0.4372837209503551)).toBe('0.4');
    expect(figure(0.14364875857306353)).toBe('0.1');
    expect(figure(1.55)).toBe('1.6');
    expect(figure(0.043)).toBe('0.043');
    expect(figure(0)).toBe('0');
    expect(figure(98_304)).toBe('98,304');
  });
});

describe('the rest', () => {
  it('marks thousands, shortens a commit, and leaves alone a moment it cannot read', () => {
    expect(count(262_144)).toBe('262,144');
    expect(short('e33f79c8047a0ceb88bfafb58e5ade622fa0dc32')).toBe('e33f79c8047a');
    expect(short('61d00beca0b7')).toBe('61d00beca0b7');
    expect(moment('not a moment')).toBe('not a moment');
    expect(moment('2026-11-13T21:42:30.212Z')).toMatch(/2026/);
  });
});
