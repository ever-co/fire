// SPDX-License-Identifier: Apache-2.0
// Waiting for the page, or a stream, to settle (for tests).

import { vi } from 'vitest';

/**
 * How long a test waits for something to become true.
 *
 * It is far above what a quiet machine needs: the whole page, with a review of thirty-two
 * candidates, settles in under two seconds. The gate's runner is shared, and there the same test
 * took 1.6 seconds on a good run and more than five on a busy one. A wait that is too short then
 * fails for the runner's load and says nothing about the page. A page that never settles still
 * fails, only later.
 */
export const SETTLE_MS = 30_000;

/** Tries the assertion until it holds, for at most `SETTLE_MS`. */
export function settled<T>(assertion: () => T | Promise<T>): Promise<T> {
  return vi.waitFor(assertion, { timeout: SETTLE_MS, interval: 20 });
}
