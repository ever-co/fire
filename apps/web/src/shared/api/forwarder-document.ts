// SPDX-License-Identifier: Apache-2.0
// The development forwarder's own document (spec F13, D-F13-10).
//
// When the forwarder refuses a request, or cannot reach Fire, it does not dress its answer as
// Fire's: it sends `{"forwarder": {"reason", "message"}}`, never `{"error": …}`. This module is
// the one definition of that document; the forwarder writes it and the client reads it. It
// holds no sentence: what a person reads comes in the document.

/** Every reason the forwarder gives, and the status it answers with. */
export const FORWARDER_REASONS = {
  METHOD_NOT_ALLOWED: 405,
  HOST_NOT_ALLOWED: 403,
  ORIGIN_NOT_ALLOWED: 403,
  BODY_TOO_LARGE: 413,
  ROUTE_NOT_FORWARDED: 403,
  STATE_ROOT_NOT_NAMED: 502,
  TOKEN_NOT_READABLE: 502,
  SERVER_NOT_REACHABLE: 502,
  SESSION_REFUSED: 502
} as const;

export type ForwarderReason = keyof typeof FORWARDER_REASONS;

export interface ForwarderDocument {
  forwarder: {
    /** The stable code of the cause. */
    reason: ForwarderReason;
    /** One fixed sentence for a person. Never built from a request. */
    message: string;
  };
}

/** The reasons that are the forwarder's own checks; the others mean Fire could not be reached. */
export function isForwarderRefusal(reason: ForwarderReason): boolean {
  return (
    reason === 'METHOD_NOT_ALLOWED' ||
    reason === 'HOST_NOT_ALLOWED' ||
    reason === 'ORIGIN_NOT_ALLOWED' ||
    reason === 'BODY_TOO_LARGE' ||
    reason === 'ROUTE_NOT_FORWARDED'
  );
}

export function isForwarderDocument(value: unknown): value is ForwarderDocument {
  if (typeof value !== 'object' || value === null) return false;
  const inner = (value as { forwarder?: unknown }).forwarder;
  if (typeof inner !== 'object' || inner === null) return false;
  const { reason, message } = inner as { reason?: unknown; message?: unknown };
  return typeof reason === 'string' && Object.hasOwn(FORWARDER_REASONS, reason) && typeof message === 'string';
}
