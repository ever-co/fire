// SPDX-License-Identifier: Apache-2.0
// Before every test file: each test starts on a page that was just loaded, with no session and
// none ended (spec F13, D-F13-32). A `401` one test was answered must not silence the next.

import { afterEach } from 'vitest';

import { resetSession } from '../shared/api/session';

afterEach(() => {
  resetSession();
});
