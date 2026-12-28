// SPDX-License-Identifier: Apache-2.0
// The dashboard's own numbers (spec F14, D-F14-6): the page's geometry and its own limits, and
// nothing else. A threshold, a speed or a size the page compared anything with would be knowledge,
// which the dashboard does not hold; the discipline test refuses a number anywhere but here.

/** The level of a page's heading: one below the dashboard's title. */
export const PAGE_HEADING_LEVEL = 2;
/** How many benchmark records may be put side by side, at least and at most (D-F14-15). */
export const COMPARE_AT_LEAST = 2;
export const COMPARE_AT_MOST = 4;
/** A series longer than this is drawn as its table only (D-F14-20). */
export const POINTS_DRAWN_AT_MOST = 2000;
