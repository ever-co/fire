// SPDX-License-Identifier: Apache-2.0
// Numbers with their units, in the page's language (spec F13, D-F13-16, D-F13-50). Renderings
// only: nothing here changes a figure that is compared with anything, because the view compares
// nothing. Sizes keep their binary units in every language; the decimal sign is the language's.

import { common, language } from '../i18n/locale';

const KIB = 1024;
const MIB = KIB * 1024;
const GIB = MIB * 1024;

const grouped = new Intl.NumberFormat(language.tag);
/** Fixed places, without grouping, as `fire plan` prints a size: `1024.00 GiB`. */
const places = (digits: number): Intl.NumberFormat =>
  new Intl.NumberFormat(language.tag, { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: false });
const twoPlaces = places(2);
const onePlace = places(1);
const twoDigits = new Intl.NumberFormat(language.tag, { minimumSignificantDigits: 2, maximumSignificantDigits: 2, useGrouping: false });
const instant = new Intl.DateTimeFormat(language.tag, { dateStyle: 'medium', timeStyle: 'medium' });
const listed = new Intl.ListFormat(language.tag, { style: 'long', type: 'conjunction' });

/**
 * A byte count in binary units, to two places. From the size at which gibibytes stop rounding
 * to nought it is gibibytes, exactly as `fire plan` prints a size.
 */
export function size(bytes: number): string {
  const units = common.size;
  if (bytes === 0) return units.bytes({ n: grouped.format(0), count: 0 });
  if (bytes >= GIB * 0.005) return units.gib({ n: twoPlaces.format(bytes / GIB) });
  if (bytes >= MIB) return units.mib({ n: twoPlaces.format(bytes / MIB) });
  if (bytes >= KIB) return units.kib({ n: twoPlaces.format(bytes / KIB) });
  return units.bytes({ n: grouped.format(bytes), count: bytes });
}

const percent = new Intl.NumberFormat(language.tag, { style: 'percent', maximumFractionDigits: 0 });

/** A share from nought to one as the language writes a percentage, to a whole per cent. */
export function share(value: number): string {
  return percent.format(value);
}

/** A whole number with its thousands marked. */
export function count(value: number): string {
  return grouped.format(value);
}

/** A figure that is not a whole number: one place, or two significant digits when it is small. */
export function figure(value: number): string {
  if (Number.isInteger(value)) return grouped.format(value);
  const magnitude = Math.abs(value);
  if (magnitude >= 0.1) return onePlace.format(value);
  if (magnitude === 0) return grouped.format(0);
  return twoDigits.format(value);
}

/** A moment in the reader's own time zone. A string that is not a moment is returned as it is. */
export function moment(iso: string): string {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? iso : instant.format(at);
}

/** Items joined as the language joins a list: `a, b and c`. */
export function list(items: readonly string[]): string {
  return listed.format(items);
}

/** The first twelve characters of a long identifier such as a commit, as `fire version` shows one. */
export function short(identifier: string): string {
  return identifier.length > 12 ? identifier.slice(0, 12) : identifier;
}
