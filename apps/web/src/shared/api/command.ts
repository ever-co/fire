// SPDX-License-Identifier: Apache-2.0
// A command's idempotency key (spec F13, D-F13-51; spec F12, D-F12-61).
//
// Made from the platform's random source when a person presses the button that sends a command
// which creates something — a run, a key — and kept with that press, so that a request which did
// not complete is sent again with the same key and the server answers with what the first one
// made. The page makes no other value it sends.

/** The shape the server takes: 16 to 64 characters of `A-Z a-z 0-9 _ -`. This one is 32. */
const BYTES = 24;
const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';

/** A new idempotency key: 24 random bytes, written six bits to a character. */
export function idempotencyKey(random: (bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer> = (bytes) => crypto.getRandomValues(bytes)): string {
  const bytes = random(new Uint8Array(BYTES));
  let key = '';
  for (let at = 0; at < BYTES; at += 3) {
    const word = ((bytes[at] ?? 0) << 16) | ((bytes[at + 1] ?? 0) << 8) | (bytes[at + 2] ?? 0);
    for (const shift of [18, 12, 6, 0]) key += ALPHABET[(word >> shift) & 63] ?? '';
  }
  return key;
}
