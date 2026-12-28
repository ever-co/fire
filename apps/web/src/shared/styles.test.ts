// SPDX-License-Identifier: Apache-2.0
// The stylesheet, measured (spec F13, A-F13-11): the contrast of every pair of colours the page
// puts text on, in both themes; a visible focus; no motion; nothing wider than a phone.

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

const css = readFileSync(fileURLToPath(new URL('./styles.css', import.meta.url)), 'utf8');

/** The custom properties of one block, by name. */
function properties(block: string): Record<string, string> {
  return Object.fromEntries([...block.matchAll(/(--[a-z-]+):\s*(#[0-9a-f]{6})\s*;/g)].map((match) => [match[1], match[2]]));
}

const lightBlock = /:root\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
const darkBlock = /@media \(prefers-color-scheme: dark\)\s*\{\s*:root\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
const themes = { light: properties(lightBlock), dark: properties(darkBlock) };

/** The relative luminance of a colour, as the accessibility guidelines define it. */
function luminance(hex: string): number {
  const channels = [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16) / 255);
  const [red, green, blue] = channels.map((value) => (value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4));
  return 0.2126 * (red ?? 0) + 0.7152 * (green ?? 0) + 0.0722 * (blue ?? 0);
}

function contrast(one: string, other: string): number {
  const [lighter, darker] = [luminance(one), luminance(other)].sort((a, b) => b - a);
  return ((lighter ?? 0) + 0.05) / ((darker ?? 0) + 0.05);
}

/** Every pair the stylesheet puts text on: the text's colour, then what is behind it. */
const TEXT_PAIRS: [string, string][] = [
  ['--text', '--page'],
  ['--text', '--surface'],
  ['--text', '--code'],
  ['--quiet', '--page'],
  ['--quiet', '--surface'],
  ['--link', '--page'],
  ['--link', '--surface'],
  ['--mark', '--page'],
  ['--notice-text', '--notice'],
  ['--button-text', '--button']
];

/** What is drawn as a line or an outline, against what it is drawn on: 3 to 1 is asked of those. */
const LINE_PAIRS: [string, string][] = [
  ['--rule', '--page'],
  ['--rule', '--surface'],
  ['--focus', '--page'],
  ['--focus', '--surface'],
  ['--notice-text', '--page']
];

describe('the colours', () => {
  it('are defined for both themes, the same names in each', () => {
    expect(Object.keys(themes.light).length).toBeGreaterThanOrEqual(13);
    expect(Object.keys(themes.dark).sort()).toEqual(Object.keys(themes.light).sort());
    expect(css).toContain('color-scheme: light dark');
  });

  it('are the only colours: nothing else in the stylesheet names one', () => {
    const outside = css.replace(lightBlock, '').replace(darkBlock, '');
    expect(outside.match(/#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(/gi) ?? []).toEqual([]);
    const used = new Set([...outside.matchAll(/var\((--[a-z-]+)\)/g)].map((match) => match[1]));
    for (const name of used) {
      if (name === '--measure' || name === '--gap') continue;
      expect(themes.light, name).toHaveProperty(name ?? '');
    }
  });

  it.each(['light', 'dark'] as const)('give text a contrast of at least 4.5 to 1 in the %s theme', (theme) => {
    for (const [text, behind] of TEXT_PAIRS) {
      const ratio = contrast(themes[theme][text] ?? '', themes[theme][behind] ?? '');
      expect(ratio, `${theme}: ${text} on ${behind} is ${ratio.toFixed(2)} to 1`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it.each(['light', 'dark'] as const)('give lines and the focus outline at least 3 to 1 in the %s theme', (theme) => {
    for (const [line, behind] of LINE_PAIRS) {
      const ratio = contrast(themes[theme][line] ?? '', themes[theme][behind] ?? '');
      expect(ratio, `${theme}: ${line} on ${behind} is ${ratio.toFixed(2)} to 1`).toBeGreaterThanOrEqual(3);
    }
  });
});

describe('the stylesheet', () => {
  it('shows where the keyboard is, with an outline', () => {
    const focus = /:focus-visible\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
    expect(focus).toMatch(/outline:\s*0\.2rem solid var\(--focus\)/);
    expect(css).not.toMatch(/outline:\s*(none|0)\s*;/);
  });

  it('moves nothing, and says so to a browser that asks for less motion', () => {
    expect(css).toContain('@media (prefers-reduced-motion: reduce)');
    const outside = css.slice(0, css.indexOf('@media (prefers-reduced-motion: reduce)'));
    expect(outside).not.toMatch(/\b(animation|transition|@keyframes)\b/);
    expect(outside).not.toMatch(/scroll-behavior:\s*smooth/);
  });

  it('fixes no width a phone cannot give: 320 pixels is 20rem', () => {
    const fixed = [...css.matchAll(/(?:^|[\s;{])(?:min-)?width:\s*([0-9.]+)(rem|px|em)\s*;/g)].map((match) => ({
      value: Number(match[1]),
      unit: match[2]
    }));
    for (const { value, unit } of fixed) expect(unit === 'px' ? value : value * 16).toBeLessThanOrEqual(320);
    // Every column can shrink to nothing, and long words may break anywhere.
    for (const columns of css.matchAll(/grid-template-columns:\s*([^;]+);/g)) expect(columns[1]).toContain('minmax(0,');
    expect(css).toContain('overflow-wrap: anywhere');
    expect(css).toContain('white-space: pre-wrap');
    expect(css).not.toMatch(/overflow(-x)?:\s*(scroll|auto)/);
  });

  it('names no physical direction, so a language written right to left needs no second stylesheet', () => {
    // D-F13-50: `margin-inline-start`, never `margin-left`; `inset-block-start`, never `top`.
    const rules = css.replace(/\/\*[\s\S]*?\*\//g, '').replace(/@media[^{]*\{/g, '{');
    const declarations = [...rules.matchAll(/(?:^|[;{\s])([a-z-]+)\s*:\s*([^;{}]+);/g)].map((match) => ({
      property: match[1] ?? '',
      value: (match[2] ?? '').trim()
    }));
    expect(declarations.length).toBeGreaterThan(100);
    const physical = declarations.filter(
      ({ property, value }) =>
        /(^|-)(left|right|top|bottom)(-|$)/.test(property) ||
        (/^(text-align|float|clear|caption-side)$/.test(property) && /\b(left|right)\b/.test(value)) ||
        // Four values for a box's sides name the left one last, whatever the language.
        (/^(margin|padding|inset|border-(width|style|color))$/.test(property) && value.split(/\s+/).length === 4)
    );
    expect(physical.map(({ property, value }) => `${property}: ${value}`)).toEqual([]);
  });

  it('makes every control at least 24 by 24 pixels (WCAG 2.2, 2.5.8): 1.5rem', () => {
    const rule = (selector: RegExp): string => css.match(new RegExp(`${selector.source}[^{]*\\{([^}]*)\\}`, 'g'))?.join('\n') ?? '';
    const atLeast = (block: string, property: RegExp): boolean =>
      [...block.matchAll(new RegExp(`${property.source}:\\s*([0-9.]+)rem`, 'g'))].some((match) => Number(match[1]) >= 1.5);
    const buttons = rule(/(?:^|\n)button\s*/);
    expect(atLeast(buttons, /min-height/) && atLeast(buttons, /min-width/)).toBe(true);
    const choices = rule(/input\[type='radio'\]/);
    expect(atLeast(choices, /(?:^|\s)width/) && atLeast(choices, /(?:^|\s)height/)).toBe(true);
    expect(atLeast(rule(/(?:^|\n)select,\s*input\[type='text'\],\s*summary\s*/), /min-height/)).toBe(true);
  });

  it('says nothing by colour alone: a notice differs by the line beside it as well', () => {
    for (const kind of ['missing', 'empty', 'unreachable']) {
      expect(css).toMatch(new RegExp(`\\.notice\\[data-kind='${kind}'\\][^{]*\\{[^}]*border-inline-start-style`));
    }
  });
});
