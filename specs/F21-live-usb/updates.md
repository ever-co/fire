# F21 · Authenticated refresh

## D-F21-8 — Start from the boot image's trust roots

Each boot has new private state. After state initialization, run the refresh helper as
the desktop user. The immutable base pins a KB channel and a minimum release. Production
uses the keys compiled into Fire. A development image marks itself explicitly and uses
only the public keys in its read-only image. Neither downloaded nor persistent content
supplies a trust root, executable, alternate channel or verifier argument.

Check the embedded copy, the previously accepted release and a local inbox on the same
verified USB. Allow a short HTTPS check when the user has explicitly configured one.
Offline boots never require a network request. Stage bounded copies in private temporary
storage. Use Fire's KB verifier and parser with temporary state before activation. Require
a fresh release supporting live setup with an embedded model and a matching embedded
processor fallback. New pins that would break offline setup require a new base.
Install the highest valid candidate through Fire
again. Retain the last accepted release number and manifest digest on the data volume.
Reject a lower release or different bytes with the same number. Invalid input cannot
advance the floor. If nothing eligible remains, report failure and leave the session
without an active KB. A newer valid release can recover an expired base.

## D-F21-9 — Refresh the creator's base before image construction

Keep the existing creator manifest and detached signature. A second signed document
binds its exact bytes to a monotonically increasing sequence and validity interval ending
no later than the embedded KB expiry. Check both signatures against the independently
provisioned creator public key. Authenticate metadata before fetching an image. Verify
its length, digest and original partition geometry before atomically selecting it.
Publish a path to the compatible catalogue for the creator. Optionally pass that path
to the creator's file-only image command after validation. A failed refresh cannot
replace the last known good catalogue. Refresh never authorizes writing a USB device.

## Acceptance

- **A-F21-7.** Exercise offline and opt-in sources, no network by default, invalid
  signatures, stale and conflicting releases, corrupt archives and power loss before
  publication. Show a fresh signed upgrade survives a new session.
- **A-F21-8.** Reject a modified catalogue, stale signed feed, rollback, unsafe URL or
  corrupt image. Reuse an unchanged verified image. Keep the creator's existing signature
  and media checks in force.
- **Limits.** Expiry depends on the system clock. A removable writable volume cannot
  prove its own history after an attacker restores or erases its entire state. The base
  floor remains fixed. A separate trusted minimum can strengthen first-use policy.
