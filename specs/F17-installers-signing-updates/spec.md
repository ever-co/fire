# F17 — Installers, signing and updates

**Status:** M0 is written in full (§3–§6): the build pipeline for six targets, unsigned, and the shape of the
release manifest. Installers, signing, the updater and uninstall are outlined in §7 for M7. **M4 (§8):**
`fire-helper` built, packaged, placed where an administrator's prompt may trust it, signed when a key exists, and
removed after the ledger's open entries. **M7 (§9):** releases published per channel, signed installers and
desktop bundles, the per-user service registered at install, self-update with a watchdog and rollback, and
uninstall of Fire itself — every step usable unsigned in development, and on `edge` with a development key,
without the release signing keys. **M8 (§9.9):** the system service per system,
`fire install|service|uninstall --scope system`, and the machine's stand-in that the tests use instead of the
machine.

**Owns:** `.github/workflows/ci.yml`, `crates/xtask` (release tooling), `packaging/`, `crates/fire-update`
(from M7) and `crates/fire-launch` (from M7, Windows only).
**Depends on:** F01 (types), F15 (the binary).

## 1. Why

Fire must be native on every machine it tunes: under emulation the probe would describe an emulated processor,
and every decision after that would be wrong. So there are six builds from the first day, and the pipeline that
makes them is part of the product. The release manifest is fixed early too, because the updater, the one-line
installers and a controller all read it, and each of them must be able to refuse a release it cannot verify.

## 2. Scope

**In (M0).** The continuous-integration workflow: checks, six cross-builds, format checks on the binaries, a
draft `release.json`. The manifest type and its schema.
**Out (M0).** Anything signed. Installers. The updater. Publishing a release anywhere.
**Never here.** Knowledge-base updates (F03). Engine, driver and model updates — those are runs (F09, F04).

## 3. Decisions (M0)

**D-F17-1 — Six targets.**

| Operating system | Architecture | Rust target in the pipeline | Binary |
|---|---|---|---|
| Linux | x86-64 | `x86_64-unknown-linux-gnu` | `fire-x86_64-unknown-linux-gnu` |
| Linux | ARM64 | `aarch64-unknown-linux-gnu` | `fire-aarch64-unknown-linux-gnu` |
| macOS | ARM64 | `aarch64-apple-darwin` | `fire-aarch64-apple-darwin` |
| macOS | x86-64 | `x86_64-apple-darwin` | `fire-x86_64-apple-darwin` |
| Windows | x86-64 | `x86_64-pc-windows-gnullvm` | `fire-x86_64-pc-windows-gnullvm.exe` |
| Windows | ARM64 | `aarch64-pc-windows-gnullvm` | `fire-aarch64-pc-windows-gnullvm.exe` |

No universal macOS binary and no 32-bit build.

**D-F17-2 — Minimum systems.** Windows 10 22H2 and Windows 11; macOS 14; Linux with glibc 2.35 or newer. The
Linux binaries are linked against glibc 2.35 symbols at most, and the pipeline checks it. The macOS binaries are
built with a deployment target of 14.0.

**D-F17-3 — The pipeline runs on the project's own runners, on Linux x86-64 only.** There are no Windows,
macOS or ARM64 build machines, and the hosted runners of the code host are not used. Every target is therefore
cross-built from Linux. The workflow is `.github/workflows/ci.yml`, named `ci`, with two jobs:

| Job | Does |
|---|---|
| `rust` | formatting, lints with warnings as errors, all tests, the schema drift test, the dependency policy (licences, bans, sources, advisories) |
| `targets` | six release builds of `fire`, one step per target; file type and SHA-256 of each; format checks; runs the Linux x86-64 binary; writes a draft `dist/release.json` |

It runs on pull requests into `develop`, `stage` and `main`, on pushes to those branches (not for changes that
touch only the docs), and on demand.

**D-F17-4 — No vendor development kit is downloaded.** Not the macOS one and not the Windows one; this is a
standing rule of the build pipeline. The macOS targets are linked with a zig-based linker that carries its own
system-library stubs; the Windows targets with the open-source LLVM MinGW toolchain. **Consequence for every
crate:** a dependency that needs a vendor kit or a system framework at link time cannot be in the default build.
If one is needed, the dependency is changed, loaded at run time, or built on a machine of that platform — the rule
does not bend.

**What the rule does *not* say.** It does not say "no dependency may compile C". Both toolchains above are
complete C/C++ cross-compilers with their own headers and libc, so a build script that compiles C and assembly is
served for all six targets, and such a dependency is allowed. The rule is about the *kit* — Apple's or
Microsoft's, neither of which may be put on a Linux machine — and about a library or certificate store taken
from the machine at link time, which is the thing a kit would have to supply.

This is written out because the narrower reading leads to a network layer shipped as a trait with no
implementation (F03's Q-F03-1). The test of the rule is the `targets` job: if the six builds are green, the
dependency is within it. That job also runs the cross-built Linux binary against a real server, so "it links"
and "it works" are both proven rather than argued.

**D-F17-5 — Every downloaded build tool is pinned** by version and SHA-256, and verified before use. Actions are
pinned by commit. The pins are listed in [plan.md](plan.md) and live in the workflow file.

**D-F17-6 — The binary is self-contained.** One file, no installer needed to run it. The Windows binaries import
only libraries that ship with Windows (the pipeline fails if a toolchain runtime library is imported); the Linux
binaries need only glibc; the macOS binaries only the system library.

**D-F17-7 — Channels.** `edge` is built from `develop`, `beta` from `stage`, `stable` from `main`. A pull request
build is `edge` and is never published.

**D-F17-8 — The release manifest, `release.json`.** One per release and channel. Type `ReleaseManifest` in
`fire-types`; schema `schemas/release.schema.json`.

```json
{
  "schema_version": 1,
  "product": "ever-fire",
  "version": "0.1.0",
  "channel": "edge",
  "sequence": 1794571200,
  "commit": "a1fcc0e2b3c4d5e6f708192a3b4c5d6e7f809102",
  "built_at": "2026-11-13T10:00:00.000Z",
  "signed": false,
  "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
  "artifacts": [
    {
      "kind": "cli",
      "target": "x86_64-unknown-linux-gnu",
      "os": "linux",
      "arch": "x86_64",
      "file": "fire-x86_64-unknown-linux-gnu",
      "bytes": 2468104,
      "sha256": "…64 hexadecimal characters…"
    }
  ],
  "signatures": []
}
```

- `sequence` only ever rises within a channel; a client refuses a manifest whose sequence is lower than the last
  one it accepted (anti-rollback). In M0 it is the commit time in seconds.
- `artifacts[].kind` is `cli` now; `helper` and `desktop` are added in M4 and M7.
- `signatures` is empty and `signed` is `false` in M0. A signature entry will be
  `{ "key_id", "algorithm": "ed25519", "value" }` over the canonical bytes of the manifest without `signatures`.
- A client must treat a manifest with `signed: false` or with no valid signature as **not installable**. M0
  manifests are for inspection only.

**D-F17-9 — The manifest is written by a tool, not by hand.** `cargo xtask release-manifest` reads the built
files, computes sizes and hashes, and serialises the typed manifest. `xtask` is a workspace crate that is never
shipped.

**D-F17-10 — Nothing is published in M0.** The six binaries and the draft manifest exist only inside the pipeline
run, where their hashes are printed.

## 4. Per operating system

| | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Built in M0 | yes, cross-built, unsigned | yes, cross-built (x86-64 natively), unsigned | yes, cross-built, unsigned |
| Run by the pipeline | no (no Windows machine) | x86-64 only | no (no Mac) |
| Checked by the pipeline | file type; imported libraries | file type; highest glibc symbol version ≤ 2.35 | file type |
| Runs on a user's machine in M0 | expected; a warning for an unsigned program is normal; not yet tried | yes | not yet tried: the system quarantines a downloaded unsigned program until the user allows it, and ARM64 code must carry at least an ad-hoc signature, which the linker is expected to add |
| Signed | M7 | M7 (signature in the manifest) | M7 (and notarised) |

**Not on a platform, on purpose:** the macOS and Windows binaries are **not executed** by the pipeline in M0. The
M0 exit demo runs them by hand on one machine per operating system (F20).

## 5. Acceptance criteria (M0)

- **A-F17-1** The `rust` job fails on a formatting difference, a lint warning, a failing test, a schema drift, a
  dependency with a licence outside the allow-list, and a known advisory.
- **A-F17-2** The `targets` job produces six binaries with the names of D-F17-1, each in its own step.
- **A-F17-3** The job prints the file type and SHA-256 of each binary; the types are ELF x86-64, ELF aarch64,
  Mach-O arm64, Mach-O x86-64, PE x86-64 and PE aarch64.
- **A-F17-4** The job fails if a Linux binary needs a glibc symbol newer than 2.35, or if a Windows binary
  imports a toolchain runtime library.
- **A-F17-5** The job runs `fire --version` and `fire state init` (in a temporary folder) with the Linux x86-64
  binary and both succeed.
- **A-F17-6** `dist/release.json` is written by `cargo xtask release-manifest`, lists six artifacts with size
  and SHA-256, has `signed: false`, and reads back as the typed manifest whose schema is
  `schemas/release.schema.json`.
- **A-F17-7** No step downloads a vendor development kit, and every downloaded tool is checked against its
  pinned SHA-256 before it is unpacked.

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F17-1** | The released Windows binaries: the LLVM MinGW targets built in the pipeline, or the vendor's own targets built on a Windows machine? | The pipeline's builds are the release candidates until a Windows build machine exists. The choice is revisited before M7 with measurements (start-up, size, security-software behaviour). |
| **Q-F17-2** | How is `sequence` produced for real releases? | Commit time in seconds for `edge`; for `beta` and `stable` a counter kept by the release job (M7). |
| **Q-F17-3** | How does a macOS build reach the keychain and other system frameworks, when the pipeline cannot link them? | Open until M1. Candidates: load the framework at run time; or build the macOS binaries on a Mac. No M0 code needs it. |
| **Q-F17-4** | Is the draft manifest kept as a pipeline artifact? | No in M0: it is printed. Uploading starts with the first published `edge` release. |
| **Q-F17-5** | Must the pipeline also run the ARM64 Linux binary under emulation? | No. Emulation would add a slow, fragile step; the binary is run on a real ARM64 machine in the exit demo. |
| **Q-F17-6** | Debug symbols in release binaries. | Built without debug information and not stripped in M0: stripping a macOS binary on Linux must keep its ad-hoc signature valid, which is settled with signing in M7, together with a separate symbol file per target. |
| **Q-F17-7** | Is `--locked` used in the pipeline? | Yes: a build that would change `Cargo.lock` fails. |

## 7. Later milestones (outline)

| Milestone | What | Notes |
|---|---|---|
| M3 | publish `edge` builds; the manifest uploaded with them | where they are published: D-F17-24 |
| M4 | `fire-helper` as a second artifact kind; elevation per operating system | F04 |
| M7 | `packaging/`: one-line installers (`install.sh`, `install.ps1`) that only download and verify; desktop bundles (Windows installer, macOS disk image, Linux AppImage / deb / rpm) | per-user, no admin rights |
| M7 | signing: the release key and manifest signatures; Windows code signing; macOS signing and notarisation; a development key that released builds do not trust | the release maintainers hold the keys |
| M7 | `crates/fire-update`: check a channel daily, verify signature and sequence, atomic swap of the binary, restart the service, health check, automatic rollback | patch releases may install automatically (opt-in); others ask |
| M7 | service registration per scope: user unit / agent / logon task; system unit / daemon / service | D-F01-11's scopes |
| M7 | uninstall of Fire itself over the ownership manifest; models kept unless asked | F01 |
| M8 | managed updates: only the controller applies a release | F19 |

The M3 row (publishing) and every M7 row are made concrete in §9; the M4 row in §8.

## 8. M4 — the helper shipped with Fire

F04 §11 built `fire-helper`, the only program of Fire that runs as an administrator, and F04 asked this spec
for two things (`AR-F17-1`, `AR-F17-2`): install it beside `fire`, signed as `fire` is, with the polkit action
on Linux, removed on uninstall after the ledger's open entries are applied; and, where the per-user service is
registered, read the account's lingering. M0's pipeline builds `fire` alone and has no installer. This section
is the M4 part of what §7 outlines for M7 — enough that a helper can be built, packaged, placed where an
administrator's prompt may trust it, and taken away again. The one-line installers that download, the desktop
bundles, the updater and the service registration stay M7.

**The rule of the build machine holds.** Nothing here is installed, elevated or changed on the computer the
work is done on: the installers run only in the pipeline's container, into a folder of the job's, and on test
machines.

**D-F17-11 — The helper is the second artifact of every target.** Each of the six build steps builds both
binaries in one call (`-p fire-cli -p fire-helper`); `dist/` gets `fire-helper-<target>` (`.exe` on Windows)
beside `fire-<target>`; the file-type, glibc-floor and imported-library checks of A-F17-3 and A-F17-4 apply to
both. `release.json` lists the helper as `kind: helper` with its size and SHA-256 (the member D-F17-8 named for
M4); `--require-all` requires both kinds for all six targets; any other file whose name starts with `fire-` is
still refused. *Reason:* the helper's digest in the manifest is what lets a later installer or updater refuse a
helper that is not the release's (`AR-F17-1`).

**D-F17-12 — One package per target, made by a tool.** `cargo xtask package --dist dist --target <t>
[--version <v>]` writes `dist/packages/ever-fire-<version>-<target>.tar.gz` for Linux and macOS and `.zip` for
Windows, holding one folder `ever-fire-<version>-<target>/` with:

| File | Linux | macOS | Windows |
|---|---|---|---|
| the programs | `fire`, `fire-helper` (mode 0755) | the same | `fire.exe`, `fire-helper.exe` |
| the installer | `install.sh` (0755) | `install.sh` (0755) | `install.ps1` |
| the polkit action | `co.ever.fire.helper.policy` (0644) | — | — |
| the manifest | `release.json`, the release's own bytes | the same | the same |
| the licence | `LICENSE` | the same | the same |

Entries are sorted, their times are the commit's, owner and group are 0: the same binaries give the same bytes.
The `zip` is written with the deflate the workspace already has; `xtask` is never shipped, so no archive writer
enters Fire. The pipeline prints each package's SHA-256. A package is not listed in `release.json` and nothing
is published in M4 (D-F17-10; §9 publishes, D-F17-24).

**D-F17-13 — Where each file goes.** The installers and Fire's own lookup keep this one table.

| | Windows | Linux | macOS |
|---|---|---|---|
| `fire`, for the person (default) | `%LOCALAPPDATA%\Programs\Ever Fire\fire.exe` | `~/.local/bin/fire` | `~/.local/bin/fire` |
| `fire`, for the machine (`-Scope Machine`; `--prefix /usr/local`) | `%ProgramFiles%\Ever Fire\fire.exe` | `/usr/local/bin/fire` | `/usr/local/bin/fire` |
| `fire-helper` | beside `fire.exe` | `/usr/libexec/ever-fire/fire-helper`, root, 0755 | `/usr/local/libexec/ever-fire/fire-helper`, root:wheel, 0755 |
| the polkit action | — | `/usr/share/polkit-1/actions/co.ever.fire.helper.policy`, root, 0644 | — |
| what the installer placed | `installed.txt` beside `fire.exe` | `<prefix>/share/ever-fire/installed.txt` | the same |

Fire looks for the helper beside its own program first, then at the system's place above (Linux, macOS), by
absolute path and never through `PATH` (amends D-F04-72, which had no macOS place). On Linux and macOS the helper
is placed only when the person asks (`--helper`), because placing it needs an administrator; without it Fire
works and every step that needs one is `ELEVATION_UNAVAILABLE` at plan time, as before.

**D-F17-14 — Only a helper an administrator alone could replace is started elevated** (Linux, macOS). Before it
starts the helper through `pkexec` or `sudo`, Fire checks the file and every folder above it: not a link, owned
by root, writable by no group and no other account. A helper that fails is not used:
`ELEVATION_UNAVAILABLE`, at plan time, with "the helper could be replaced by a program running as you; place it
with the installer's `--helper`". *Reason:* the helper runs as root after one prompt. A file the person's
account can write could be swapped by any program that account runs, and the prompt would then approve that
program. This is the rule `sudo` keeps for its own files. *Amends* D-F04-72's "or beside `fire` for an unpacked
install": beside `fire` is used only where that folder passes too (`/usr/local/bin`).
*Windows* has no such check in M4: the system's prompt names the program's publisher from its signature. The
programs of `beta` and `stable` builds are signed by Ever Co. LTD (D-F17-19), so the prompt names it; `edge` builds
are not, and the prompt says "unknown publisher" for their helper, which is true. From the first signed build,
Fire is to check before it elevates that the helper carries a valid signature of `fire.exe`'s own publisher; that
check is not built yet. A machine install (`-Scope Machine`) places both programs where only an administrator
writes.

**D-F17-15 — The polkit action.** `packaging/linux/co.ever.fire.helper.policy.in`, filled with the helper's
path:

- action `co.ever.fire.helper`; the message "Ever Fire needs an administrator to make one change to this
  machine", and a description that names the request file as the one thing it acts on;
- defaults `allow_any`, `allow_inactive` and `allow_active` all `auth_admin` — never `auth_admin_keep` (nothing
  is kept between two calls, D-F04-73), never `yes`;
- the annotation `org.freedesktop.policykit.exec.path` naming the helper's absolute path. `pkexec` uses an
  action, and its message, only for the program that annotation names exactly; for any other program it uses
  the system's generic action, whose default is also an administrator's password. So the file changes what the
  person reads, never who may approve.

The package carries it filled with `/usr/libexec/ever-fire/fire-helper`, and the helper's place is fixed
(D-F17-13), so it is installed as the package carries it. A test reads the file: well-formed XML, the three
defaults `auth_admin`, no `_keep`, the annotation equal to D-F17-13's place.

**D-F17-16 — macOS: how `sudo` finds it.** It does not search: Fire passes the helper's absolute path after
`--` (D-F04-73), `sudo` resets the environment, and the helper reads nothing of it but `SUDO_UID` (D-F04-76).
`/usr/local/libexec/ever-fire/` is root's, so the helper passes D-F17-14. The graphical prompt stays M7 (F04,
Q-F04-14).

**D-F17-17 — The installers of M4 install from the package they sit in.** `install.sh` (Linux, macOS; POSIX
shell) and `install.ps1` (Windows PowerShell 5.1):

1. read `release.json` beside them and find this target's `cli` and `helper` entries; compute each file's
   SHA-256 and refuse any difference, naming the file;
2. refuse a manifest with `signed: false` unless `--unsigned` (`-Unsigned`) is given, which says that this is
   an unsigned build for testing (D-F17-8: an unsigned manifest is not installable). Until the release key
   exists every build is unsigned. The script checks digests only: the manifest's signature is verified by the
   one-line installer and the updater (M7), not by a shell;
3. place `fire` for the person (no administrator) or the machine (`--prefix`, `-Scope Machine`);
4. with `--helper` (Linux, macOS) place the helper and, on Linux, the policy through `sudo` — the person's own
   prompt, asked by a script they started, never by Fire; on Windows the helper goes beside `fire.exe` always;
5. never change `PATH` silently: the unix script prints the line to add; `install.ps1 -AddToPath` adds the
   folder to the person's own `Path`;
6. write `installed.txt`: every file it placed, one absolute path per line.

`--destdir <dir>` (unix) places everything under a folder instead of `/`, so the pipeline can install the whole
layout without touching its container. A download-and-verify installer that fetches the package is M7
(D-F17-30).

**D-F17-18 — Uninstall applies what is open before it takes the helper away** (`AR-F17-1`).
`install.sh --uninstall` and `install.ps1 -Uninstall`:

1. run `fire undo --all` as the person, which takes back their runs — the helper's own changes through the
   helper, with its prompt. A failure stops the uninstall and leaves everything, saying what is left;
2. ask the helper's ledger whether anything is still open: `fire-helper --open` reads the ledger (everyone may
   read it, D-F04-74) and prints each effect that began (an `intent` of an `apply`) and whose last line is not
   `undone` — `done`, `failed` and `undo_failed` all leave something — for any account and any state root,
   and exits 0 when none is open and 3 when some are. It needs no administrator and changes nothing;
3. none open: remove the helper, the policy and the system root's `helper/` folder (through `sudo`, or an
   elevated PowerShell for `-Scope Machine`); some open: keep the helper and its folder and say whose they are
   (account, state root, run), because the ledger is the only record of how to undo them;
4. remove every file `installed.txt` lists, then `installed.txt`. The state root is the person's and is kept;
   the script says where it is.

On Windows, only an administrator who received exit 0 from the helper may remove the ledger. Find the machine
data folder as in D-F01-62. Check the owner and reject reparse points at each step down to the ledger. Remove
only the helper's two known files and the empty folder. If a folder is unsafe, a file is unexpected or the
helper is missing, leave the ledger in place. The installer's path checks can be tested independently of
installation by parsing its PowerShell functions and running only the read-only checks.

**D-F17-19 — Signing is wired: each system's programs with the publisher's identity, the documents with the release
key.** Each step runs only on a build of `stage` or `main` (never for a pull request: CI signs there alone) and only
when its secret exists; otherwise it prints what it skipped and why. A build of `stage` or `main` that was not given a
Windows secret or the release key ends red before it publishes: a published sequence is never built again, so an
unsigned one could not be repaired. What the two channels do without Apple's secrets is D-F17-85.

| What | How | Secret (held by the release maintainers) |
|---|---|---|
| Windows: `fire.exe`, `fire-helper.exe`, `fire-launch.exe` and the desktop program of both targets, the stamped one-line `install.ps1`, and the desktop app's two installers with the uninstaller inside each (§9.15) | Authenticode as the project's publisher, **Ever Co. LTD**: a certificate profile of Azure Trusted Signing (endpoint `https://eus.codesigning.azure.net/`, account `ever`, profile `ever-public-trust`), the one identity every Ever Windows program signs with. `jsign` (`--storetype TRUSTEDSIGNING`) on a Java runtime, both pinned by version and SHA-256 (plan); an access token by the client-credentials grant (scope `https://codesigning.azure.net/.default`), masked, reaching `jsign` through its environment; SHA-256 and an RFC 3161 timestamp (`http://timestamp.acs.microsoft.com`). Then every file through `osslsigncode verify` (pinned by version and SHA-256 as well) against the pinned root, Microsoft Identity Verification Root Certificate Authority 2020: the signature, the revocation lists its certificates name (read online), the signer's common name and the timestamp must all hold, or the run fails. `scripts/ci/windows-sign.sh` | `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`: a service principal that may sign with the profile, in the pipeline's secret store |
| macOS: `fire` and `fire-helper` of both targets | Developer ID signing and notarisation from Linux with a pinned `rcodesign` (D-F17-27, §9.17). `scripts/ci/macos-sign.sh` | as D-F17-27 |
| the manifest (every target; the Linux signature) | `cargo xtask release-manifest … --sign-key-env FIRE_RELEASE_KEY`: Ed25519 over the canonical bytes of the manifest without `signatures` (keys sorted, no spaces); `key_id` = the first 16 hexadecimal characters of the SHA-256 of the public key; `signed: true` | `FIRE_RELEASE_KEY` (the 32-byte seed, hexadecimal) |

The Windows step is proven on **every** run without the publisher's identity: a certificate made in the job and
thrown away signs, with the same `jsign`, copies of the eight programs, of `install.ps1` and of each installer, and `osslsigncode verify`
must pass with it as the trust root. A certificate of the profile lives a few days and the service renews it; the
timestamp keeps a signature valid after its certificate has expired. A script is signed as text, and Windows
PowerShell reads a script without a byte-order mark in the computer's own code page, so `install.ps1` holds only
ASCII and the step refuses a script that does not. The package's copy of `install.ps1`, filled per target inside
its archive, is not signed. The manifest's signing is proven by `xtask`'s tests (sign, verify, one byte changed fails). Packages are made
after signing, so a signed build packages signed programs.

**D-F17-20 — Lingering is read where the per-user service is registered** (`AR-F17-2`; F04 D-F04-101). The
registration is M7 (D-F17-34); what it calls is built now: `fire_helper::linger_note(system, account)` answers
`Keeps` (lingering on), `StopsAtSignOut` (off: the sentence "the service stops when you sign out" and the offer
of the `linger` step), `Unknown` (the read gave nothing: "whether it keeps running after you sign out is not
known", and no offer) or `NotApplicable` (Windows, macOS: what "per-user" means there). The offer is a step of
its own, consented as every S3 action is, never set silently; until the `linger` setting is in the signed
recipe schema (`KR-51`) the offer is the sentence alone.

**D-F17-21 — Proven where.**

| Claim | Proven by | Its runtime proof needs |
|---|---|---|
| Six helpers build and pass the type, glibc and import checks; the manifest lists twelve programs | the pull request's `targets` job | — |
| Six packages, reproducible from the same binaries | `xtask`'s tests (written, read back, the same bytes twice); the `targets` job | — |
| `install.sh` places and removes the person's files and, under `--destdir`, the helper and the policy; a changed byte is refused; an unsigned manifest without `--unsigned` is refused | the `targets` job, on the Linux x86-64 package | — |
| The polkit file | a test over the file | `pkexec` showing its message on a Linux desktop |
| D-F17-14's check | unit tests over the rule; a test over a file the test user owns | a helper installed by `--helper` on Linux and macOS |
| `fire-helper --open` | the helper's tests over a ledger | — |
| `install.ps1` | parsed by PowerShell's own parser on the development machine; never run there | a Windows 10 or 11 machine, per user and per machine |
| Authenticode signing | a certificate made in the job, every run; on `stage` and `main` the publisher's signature, its signer and its timestamp, by `osslsigncode verify` against the pinned root | the prompt naming the publisher on a Windows machine |
| Uninstall with an open ledger entry | the helper's tests over `--open` | a test machine that ran an S3 step |
| `linger_note` | over `FakeSystem` | a Linux machine with lingering on and off |

**Acceptance (M4).**

- **A-F17-8** The `targets` job builds six helpers, checks them like `fire`, and `release.json` lists twelve
  artifacts, six `cli` and six `helper`.
- **A-F17-9** `xtask package` writes one archive per target with D-F17-12's files and modes; two runs over the
  same files give the same bytes; a missing helper fails.
- **A-F17-10** On the Linux package: `install.sh --unsigned --prefix <tmp>` places `fire` and `installed.txt`;
  with `--helper --destdir <tmp>` the helper and the policy land at D-F17-13's places under the folder; a file
  changed by one byte is refused before anything is placed; without `--unsigned` an unsigned manifest is
  refused; `--uninstall` removes everything `installed.txt` lists.
- **A-F17-11** The polkit file passes D-F17-15's test.
- **A-F17-12** D-F17-14: a helper or a folder above it that is a link, not root's, or writable by group or
  others is refused; one that is root's and 0755 all the way up is accepted.
- **A-F17-13** `Ledger::open` (what `fire-helper --open` prints) over a ledger with a `done` and no `undone`
  names that entry; after its inverse, nothing; an inverse asked of an effect that never began, or refused for
  another state root, opens nothing.
- **A-F17-14** `xtask release-manifest --sign-key-env` signs, the signature verifies with the public key, and a
  manifest changed by one byte does not; without the variable the manifest is unsigned and the tool says so.
- **A-F17-15** `linger_note` gives each of its four answers over `FakeSystem`.

## 9. M7 — releases, installers, the service, self-update and uninstall

M4 leaves a package per target that installs from the files beside it, verifies digests, refuses an unsigned
manifest without `--unsigned`, places the helper on request and takes it all away again (§8). It publishes
nothing, signs nothing with a real key and registers no service, and Fire cannot update itself. This section is
the M7 part of §7's outline: a release published per channel, two signed documents that describe
it, the one-line installers that download and verify, the desktop bundles, the per-user service registered at
install, the updater with its watchdog and rollback, and uninstall of Fire itself.

**Two rules frame it.** *The build machine's rule holds* (§8): nothing here is installed, registered, elevated or
signed with a real key on the computer the work is done on; every effect on a system is behind a trait with a
recording fake, the shell installers run only in the pipeline's container and on test machines.
*Signing keys are the release maintainers'*: every step below works without them — unsigned with an explicit
flag in development, and on `edge` with a development key a maintainer creates, as the knowledge base's `edge`
key is. A release signed by the release key changes which manifests are trusted, never the code path.

### 9.1 What a release is

**D-F17-22 — Two signed documents per release, and one pointer per channel.** A package or a bundle carries the
release's `release.json` inside it, so `release.json` cannot list them (the digest of a file that contains the
list cannot be in the list). The release is therefore described by two documents, each signed the same way:

| Document | Lists | Read by |
|---|---|---|
| `release.json` (`ReleaseManifest`, D-F17-8, grown additively) | the programs: `cli`, `helper`, and from M7 `launcher` (Windows, D-F17-34) and `desktop` (the desktop program, F16) | the updater, `fire install`, the installers |
| `bundles.json` (`BundlesManifest`, new) | the packages of D-F17-12 and the bundles of D-F17-32, with `release_sha256`, the SHA-256 of the `release.json` they carry | the updater for a bundle install, a person verifying a download |

`release.json` gains one optional field, `layout_version` (the state-root layout this release writes; absent
means 1), and `ArtifactKind` gains `launcher`. `bundles.json`:

```json
{
  "schema_version": 1,
  "product": "ever-fire",
  "version": "0.7.0-edge.1204",
  "channel": "edge",
  "sequence": 1204,
  "release_sha256": "…64 hexadecimal characters…",
  "signed": true,
  "bundles": [
    { "kind": "package", "format": "tar_gz", "target": "x86_64-unknown-linux-gnu", "os": "linux",
      "arch": "x86_64", "file": "ever-fire-0.7.0-edge.1204-x86_64-unknown-linux-gnu.tar.gz",
      "bytes": 2468104, "sha256": "…" },
    { "kind": "bundle", "format": "nsis", "target": "x86_64-pc-windows-gnullvm", "os": "windows",
      "arch": "x86_64", "file": "Ever-Fire-0.7.0-edge.1204-x86_64-setup.exe", "bytes": 0, "sha256": "…" }
  ],
  "signatures": []
}
```

`format` is one of `tar_gz`, `zip` (packages), `nsis`, `app_zip`, `dmg`, `appimage`, `deb`, `rpm` (bundles).
Each channel has a **pointer**, `latest.json`, which is not signed and need not be: everything it names is
verified against the two signed documents.

```json
{ "schema_version": 1, "product": "ever-fire", "channel": "edge", "sequence": 1204,
  "version": "0.7.0-edge.1204", "tag": "fire-edge-1204",
  "release_sha256": "…", "bundles_sha256": "…" }
```

Beside each signed document the release publishes its **payload**: `release.payload.json` and
`bundles.payload.json`, the exact bytes that were signed (the canonical form of D-F17-19). A program verifies
the document; a shell cannot rebuild a canonical form, so it verifies the payload and reads digests from the
payload alone (D-F17-30).

**D-F17-23 — The sequence includes the commit count on every channel.** Add the base recorded in
`.github/release-base` to `git rev-list --count <commit>`. This rises under merge-forward promotion
and a rebuild of a commit gives the same number, as the knowledge base's release number does.
*Amends* D-F17-8's "commit time in seconds" and answers Q-F17-2; no release was published in the old unit
(D-F17-10), so no client holds a floor in it. The version is the workspace's version on `stable`,
`<version>-beta.<sequence>` on `beta`, `<version>-edge.<sequence>` on `edge`, and `<version>-dev` for a build
outside the pipeline; the pipeline stamps it (`FIRE_BUILD_VERSION`) and `fire --version` prints it
(D-F15-5's `version`). Semantic-version order then agrees with the channels: `0.7.0-edge.1204` sorts before
`0.7.0-edge.1210`, and every pre-release before the release of the same number. The workspace version is raised
by a commit before a cascade to `main`.

**D-F17-24 — Where releases are published (supersedes D-F17-10 from M7).** A push to
`develop`, `stage` or `main` whose `targets` job is green runs a third job, `publish`, never on a pull request.
It creates a release of `ever-co/fire` tagged `fire-<channel>-<sequence>` holding: the two documents and their
payloads, the programs under their D-F17-1 / D-F17-11 names, `fire-launch-<target>.exe` for the two Windows
targets, the desktop programs and bundles that exist, the six packages, and the one-line installers of
D-F17-30 stamped for the channel. It then replaces the assets of the rolling release `fire-<channel>`:
`latest.json`, `install.sh`, `install.ps1`. A pointer is only ever moved forward: a bad release is fixed by a
newer one, never by pointing back, because a client that saw the newer sequence refuses the older (D-F17-37).
A tag that exists already — the job run again for the same commit — is left as it is: the job uploads nothing,
moves no pointer and says so, because a rebuilt program is not byte for byte the one a client has verified.
Fetching these assets needs a token; the address form for such a download is F03's to build, and this spec
shares it. Where releases are served from without a token is not decided here. The job's token can write releases of
this repository only, held in the pipeline's secret store like the knowledge base's.

**D-F17-25 — Which keys Fire trusts, per channel.** Ed25519 over the canonical bytes, `key_id` the first 16
hexadecimal characters of the SHA-256 of the public key (D-F17-19, unchanged). The public keys are compiled
into `fire-update` from `crates/fire-update/keys/<role>-<name>.pub`:

| Role | Signs | Accepted on | Secret (the pipeline's secret store, as D-F17-19) |
|---|---|---|---|
| `dev` | every `edge` release, on a push to `develop` | `edge` only | `FIRE_RELEASE_KEY_DEV`, made by a maintainer with `cargo xtask keygen`; its public half committed |
| `release` (current and next) | `beta` and `stable` releases, on pushes to `stage` and `main` | every channel | `FIRE_RELEASE_KEY` (held by the release maintainers; and `FIRE_RELEASE_KEY_NEXT` when a rotation is prepared) |

*Amends* D-F17-19's "only on a push to `stage` or `main`" for this one key: the `dev` key signs on pushes to
`develop` because nothing it signs is trusted anywhere but `edge`; every other key keeps the rule.
One valid signature by a key trusted for the document's channel is required. A signature by an unknown key id
is ignored; a signature by a trusted key id that does not verify refuses the document, without trying the others
(`RELEASE_SIGNATURE_INVALID`): a forged line is a reason to stop, not to look further. Rotation ships the next
public key in a release before any document is signed with it. **Without the release key** no `beta` or `stable`
release is published: the pipeline holds each to RC-3 first (F20, §8). A document that is unsigned all the same is refused by
the updater (`RELEASE_UNSIGNED`), which says so once in `fire status`, and the installers need `--unsigned`.

**D-F17-26 — Development trust, mirroring the knowledge base's (D-F03-12, D-F03-13).**

- `fire update --from <dir>` reads `latest.json` or `release.json` and the files from a folder (a pipeline's
  `dist/`, a downloaded release) and verifies them exactly as the network path does: the override skips the
  network, not the trust.
- `--update-keys <dir>` replaces the compiled-in keys with the `*.pub` files of a folder. It is refused without
  `--from`; every output marks the release `trust: development`; such an acceptance never raises a floor.
- `--unsigned` accepts a document with no valid signature. It is refused without `--from`, is never used by
  the automatic updater, is printed, and is recorded as `trust: unsigned` in the install manifest and the
  history; it never raises a floor.

So a developer can build two releases with `cargo xtask`, sign them with a throw-away key or not at all, and
exercise the whole updater locally, and no development release can lock a real one out.

**D-F17-27 — Platform signing in M7.** Each signing step keeps D-F17-19's rule (only on pushes to `stage` and
`main`, only when its secret exists, otherwise said; the run stops for Windows and the release key, and on `main` for
Apple too, D-F17-85) and is proven on every run with a certificate the job makes and throws away.

| What | How | Secret (held by the release maintainers) |
|---|---|---|
| Windows: `fire.exe`, `fire-helper.exe`, `fire-launch.exe`, the desktop program, the NSIS installer and its uninstaller | Authenticode as D-F17-19; the uninstaller is signed inside `makensis` through its finalising hook, so the installer carries a signed uninstaller | as D-F17-19 |
| macOS: `fire`, `fire-helper` of both targets (and the desktop program when a Mac builds it, D-F17-32) | `rcodesign`, pinned by version and SHA-256 (plan): the company's Developer ID Application certificate (EVER CO. LTD, team `9YKEUZ3T24`), hardened runtime, Apple's secure timestamp, no entitlements; then notarisation of one zip of the four through the notary service's API (§9.17) | `FIRE_MACOS_DEVELOPER_ID_P12` (the `.p12` file in base64), `FIRE_MACOS_DEVELOPER_ID_PASSWORD`, `FIRE_MACOS_NOTARY_API_KEY` (an App Store Connect team key, as the JSON document `rcodesign encode-app-store-connect-api-key` writes) |
| every target | the two documents' Ed25519 signatures (D-F17-25) | D-F17-25 |

No entitlement is needed under the hardened runtime: `fire` and `fire-helper` link only libraries of `/usr/lib` (read
from the built programs); the ones Fire opens at run time, Metal, Core Graphics and the Objective-C runtime, are the
system's, by absolute path (F02 D-F02-42), which library validation allows; Fire makes no code at run time; and every
engine is a separate process with a signature of its own or none (F10). An entitlement added later states its reason,
and `macos-sign.sh` refuses one until then. Signing is the last change to a file: the two
documents' digests, the packages and the bundles are made after it, and anything that strips a program does so
before it (settles Q-F17-6's signing half;
separate symbol files are not built yet). Without the secrets, macOS programs stay as the linker made them: the ARM64
ones with its ad-hoc signature, the x86-64 ones with none.

**D-F17-28 — The released Windows programs stay the pipeline's `gnullvm` builds in M7** (Q-F17-1). They are
the only Windows builds that exist without a Windows build machine, and D-F17-4 does not bend. The measurements
Q-F17-1 asks for (start-up, size, how security software treats them) are taken on a Windows test machine; a
switch to the vendor's targets needs a Windows build machine and the maintainers' approval.

### 9.2 Installing

**D-F17-29 — Install methods, and the install manifest `install.json`.** Every install that Fire may later update
or remove says how it was made. `fire install` writes the manifest (type `InstallManifest`, D-F17-31); the
installers write `installed.txt` beside it as in §8, for the shells. *Name:* F01 calls `fire.json` the state
root's install record (`InstallRecord`); `install.json` describes the program files, not the root, and is
called the install manifest everywhere so the two are never confused.

```json
{
  "schema_version": 1,
  "method": "script",
  "scope": "user",
  "channel": "edge",
  "version": "0.7.0-edge.1204",
  "sequence": 1204,
  "trust": "verified",
  "installed_at": "2026-11-16T10:00:00.000Z",
  "dir": "/home/you/.local/bin",
  "files": [ { "kind": "cli", "path": "fire", "sha256": "…" } ],
  "helper": { "path": "/usr/libexec/ever-fire/fire-helper", "sha256": "…" },
  "service": { "kind": "systemd_user", "name": "ever-fire.service" }
}
```

`trust` is `verified`, `development` or `unsigned` (D-F17-26). `helper` and `service` are absent when none was
placed or registered. Where Fire finds it, from its own program's path:

| Method | Made by | Manifest | Self-update (D-F17-38) |
|---|---|---|---|
| `script` | the one-line installers and the package's installer | beside `fire.exe`; `<prefix>/share/ever-fire/install.json` on Linux and macOS | yes, when the person can write `dir`; a machine install (`-Scope Machine`, `--prefix /usr/local`) gets notices only |
| `desktop` | the NSIS installer; the first start of the `.app` or the AppImage (F16) | beside `fire.exe` on Windows; for a bundle that may not be written (a signed `.app`, an AppImage) `update/install.json` in the state root | yes: the programs on Windows, the AppImage file, the `.app` folder when the person can write its folder |
| `package` | a `.deb` or `.rpm` | `/usr/share/ever-fire/install.json`, written by the package | no: notices only; the package manager owns the files |
| `unmanaged` | anything else (a program copied by hand, a build from source) | none | no: notices only |

**D-F17-30 — The one-line installers download, verify, place and register.** `install.sh` and `install.ps1`
gain a download mode, used when no `release.json` sits beside them. The pipeline publishes each stamped for its
channel, with the channel's public keys (as text the platform's tools read) and the polkit action of D-F17-15
inside, so a downloaded script needs no second file. In order:

1. *The target, native.* `uname` on Linux; on macOS `hw.optional.arm64` decides, so a shell running translated
   on Apple silicon still installs ARM64 (D-F17-1); on Windows the operating system's architecture, not the
   process's, so an x64 PowerShell on Windows on ARM installs ARM64. A Linux C library older than the
   manifest's `minimum_os.linux_glibc`, or not glibc at all, is refused before any download.
2. *The documents.* `latest.json`, then `release.json` and `release.payload.json` of the tag it names;
   `release.json`'s SHA-256 must equal the pointer's `release_sha256`. The payload is held to its signature
   (step 3) and, by `fire install`, to the document (D-F17-31).
3. *The signature, where the machine can check one.* On Linux, with an `openssl` that verifies Ed25519, the
   payload against the channel's keys, before any program is fetched. On macOS, once programs are signed,
   each program after step 4 fetched it and before it is renamed into place: `codesign --verify
   --strict` and the team id the script carries; on Windows likewise `Get-AuthenticodeSignature` valid and the
   publisher the script carries. Where none of these applies the script says that it checked digests against a manifest
   fetched over HTTPS from the release host, which is the trust a downloaded script already rests on, and goes
   on; an unsigned manifest still needs `--unsigned` (D-F17-17).
4. *The programs.* Each into a temporary file in the target folder, size capped at the manifest's, digest
   checked, mode set, then renamed into place: running the installer again is how a person updates by hand.
5. *The helper* as in §8: placed only with `--helper`, through `sudo`, on Linux and macOS; beside `fire.exe`
   on Windows. The script never asks for it on its own; it prints the command that adds it.
6. *Registration:* `fire install --method script --release <the release.json it placed> [--unsigned]
   [--no-service]` (D-F17-31).
7. *`PATH`* as in §8: printed on Linux and macOS, `-AddToPath` on Windows.

`--channel <c>` picks the channel (default: the one the script was stamped for); `--base-url <url>` fetches from
a mirror and accepts plain `http` only for a loopback address, which is how the pipeline tests the download mode
against a local server.

**D-F17-31 — `fire install` makes a placed program an install.** `fire install --method script|desktop
--release <file> [--channel <c>] [--unsigned] [--no-service] [--json]`:

1. checks that the program running is the one the release lists for this target (its own SHA-256), and that
   the payload's bytes equal the document's canonical form;
2. verifies the document's signature with the compiled-in keys (D-F17-25) and records `trust`;
3. creates the state root when there is none (D-F01-12) and sets `fire.json`'s channel;
4. writes `install.json`;
5. registers and starts the per-user service (D-F17-34) unless `--no-service`;
6. raises the channel's floor to the release's sequence, only when `trust` is `verified`.

Every step is safe to repeat. A failure in step 5 leaves the manifest written and exits `service_failed` (48):
the install is usable from a terminal and `fire service install` retries. A step before it changes nothing on
failure.

**D-F17-32 — Desktop bundles, per user and without an administrator.** The desktop program is F16's; the
bundles, their names, places, signatures and publication are this spec's.

| System | Bundle | Where it puts Fire | Built | Holds |
|---|---|---|---|---|
| Windows x64, ARM64 | `Ever-Fire-<version>-<arch>-setup.exe`, NSIS, run as the person (`RequestExecutionLevel user`) | `%LOCALAPPDATA%\Programs\Ever Fire\` — the script's folder, so the two methods are one install with one record | in the pipeline, a pinned `makensis`, from `packaging/windows/installer.nsi` | the desktop program, `fire.exe`, `fire-helper.exe`, `fire-launch.exe`, `release.json` |
| macOS ARM64, x64 | `Ever-Fire-<version>-<arch>.app.zip` (and `.dmg` when a Mac makes it) | `Ever Fire.app`, moved by the person to `~/Applications` or `/Applications` | **needs a Mac**: the desktop program links the system's frameworks, which D-F17-4 keeps off the pipeline | `Contents/MacOS/` the desktop program, `fire`, `fire-helper`; `Contents/Resources/release.json` |
| Linux x64, ARM64 | `Ever-Fire-<version>-<arch>.AppImage` | the file itself, wherever the person keeps it | in the pipeline, by F16's bundler | the desktop program, `fire`, `fire-helper`, `release.json` |
| Linux x64, ARM64 | `ever-fire_<version>_<arch>.deb`, `ever-fire-<version>.<arch>.rpm` | `/usr/bin/fire`, `/usr/libexec/ever-fire/fire-helper`, the polkit action, the desktop program when there is one — a system package, so an administrator installs it | in the pipeline, a pinned `nfpm`, from `packaging/linux/nfpm.yaml` | the same, and `/usr/share/ever-fire/install.json` (`method: package`) |

The NSIS installer ends by running `fire.exe install --method desktop --release release.json`, then
`ever-fire-desktop.exe --open-at-sign-in on`, and adds the Start menu entry that carries the application id
`co.ever.fire` for notifications; its uninstaller first runs `ever-fire-desktop.exe --open-at-sign-in off` and
`fire.exe uninstall` (D-F17-47), then removes the shell's log and web-view folders (F16 D-F16-18) and the
program folder (F16's `AR-F17-F16-4`). The `.app` and the AppImage run
`fire install --method desktop` at their first start (F16, `AR-F16-40`). A Linux package registers no per-user
service: a package's scripts run as root and do not belong in each person's session; each person's first
`fire service install` (or the desktop program) does it. **macOS desktop bundles are not built until a Mac build
machine exists**; the macOS command-line programs are complete without one.

**D-F17-33 — The helper, per method.** `script`: §8, unchanged. `desktop` on Windows: beside `fire.exe`, always.
`desktop` on macOS and Linux: a helper inside a bundle the person owns fails D-F17-14, so it is not used from
there; the desktop program shows the one command that places it with the bundled installer's `--helper` (F16).
`package`: placed by the package at D-F17-13's places, owned by root, so it passes D-F17-14 as installed.

### 9.3 The per-user service

**D-F17-34 — One per-user service per system, registered without an administrator.** It runs
`fire serve --service`: the same server, with no prompt, its log in `logs/serve.log` under the state root
(10 MiB, three files kept), and a lock held by another process **waited for** (checked every 10 s, said in the
log) instead of an exit, so a `fire serve` started by hand and the service never fight. A failure no restart
can mend — no state root (3), a newer or corrupt one (5), no access (6) — is logged and the process exits 0, so
no service manager restarts it in a loop; `fire service status` shows the reason.

| | Windows | Linux | macOS |
|---|---|---|---|
| What | a scheduled task in the person's name, at their sign-in | a systemd user unit | a launchd agent |
| Name | `\Ever\Fire` | `ever-fire.service` in `~/.config/systemd/user/` | `co.ever.fire`, `~/Library/LaunchAgents/co.ever.fire.plist` |
| Starts | `fire-launch.exe serve --service`, by absolute path | `ExecStart=<absolute path>/fire serve --service` | `ProgramArguments`: the absolute path, `serve`, `--service` |
| Restarts | the task's restart on failure: three times, a minute apart | `Restart=on-failure`, `RestartSec=10` | `KeepAlive` with `SuccessfulExit` false, `ThrottleInterval` 10 |
| Also | `Priority` 5: a task's default priority is below normal, and every engine the server starts would inherit it; no time limit; starts on battery | `WantedBy=default.target`; lingering read as D-F17-20 says | `ProcessType` `Interactive`, so inference is not throttled as background work; `AbandonProcessGroup` true (D-F17-41) |
| Registered by | `schtasks.exe /Create /TN \Ever\Fire /XML <file>` with a task document Fire writes; `/Run`, `/End`, `/Query`, `/Delete` | `systemctl --user daemon-reload`, `enable --now`; `disable --now` | `launchctl bootstrap gui/<uid> <plist>`, `kickstart`, `bootout` |
| Stops at sign-out | yes | unless lingering is on | yes |

*Why a launcher on Windows.* A scheduled task that starts a console program opens a console window at every
sign-in. `fire-launch.exe` is a program of the windowed kind that does one thing: it starts the `fire.exe` beside
it, by absolute path, with its own arguments, without a window, waits, and exits with its code — so the task's
restart rule still sees the server's exit. It reads no environment, takes no other program and is signed like
the others. *Why the system's tools and not their programming interfaces:* each is the documented, stable way to
register for the person; the files they read are rendered by pure functions and tested as text.

*Which program a bundle registers.* The path written is always one that survives the next start and the next
update: the program in the install's own folder for `script`, `desktop` on Windows and `package`;
`Ever Fire.app/Contents/MacOS/fire` for a `.app` (the swap renames the whole folder, D-F17-40, so the path holds);
and for an AppImage **the AppImage file itself** with `fire` as its first argument
(`ExecStart=<the .AppImage's absolute path> fire serve --service`), which the bundle's entry point hands to the
`fire` inside it (`AR-F16-41`). The folder an AppImage is mounted at changes at every start and is never written
into a unit. This answers F16's `AR-F17-F16-2` for a bundle on a temporary mount without a second copy of
`fire` that an update would have to keep current: the shell runs the `fire` beside it inside the mount, the
service runs the same file through the AppImage, and one swap replaces both.

*First on the Windows test machine's checklist,* because the documentation does not settle them: (1)
whether a task's restart-on-failure also fires when its program exits non-zero, not only when it cannot be
started — if it does not, `fire-launch.exe` restarts `fire.exe` itself by the same rule (three times, a minute
apart) and the task document is unchanged; (2) whether an account without administrator rights may create the
task folder `\Ever\` — if not, the task is `\Ever Fire` in the root folder, and the one-time watchdog task of
D-F17-41 `\Ever Fire update <n>` beside it.

**D-F17-35 — `fire service`, behind a trait.** `fire service install [--no-start] | uninstall | start | stop |
restart | status [--json]`. `status` gives `{registered, kind, name, running, pid, since, last_exit, linger}`.
Every system call goes through `fire_update::service::ServiceManager` (`register`, `unregister`, `start`,
`stop`, `status`) with a recording fake; the unit file, the property list and the task document are rendered by
pure functions and compared with fixture files. On Linux, registration calls `linger_note` (D-F17-20) and shows
its sentence. **System scope** (a Windows service under a virtual account, a system unit with its own user, a
launchd daemon) is recorded in plan.md and built in M8 with F19, because only a controller installs at system
scope; in M7 `--scope system` is `unsupported_platform` (7) with `SYSTEM_SERVICE_NOT_BUILT`. The desktop
program starts and stops the service through these commands (F16), and relies on three things of them (F16's
`AR-F15-F16-2`): on an account with no service manager every sub-command, `status` included, refuses with
`SERVICE_MANAGER_UNAVAILABLE` (48) before it changes anything; `install` registers the service to start at
sign-in and starts it unless `--no-start`; `install` and `start` return only when the server answers its status
(0), or when it has exited — with the code its last line in `logs/serve.log` names (3, 5 or 6) — or after 60
seconds with `SERVICE_START_FAILED` (48). The dashboard's setting `service.at_sign_in` (F14 `AR-F12-F14-8`) is
`registered` read, and set through `install` (on) and `uninstall` (off).

### 9.4 Updating Fire itself

**D-F17-36 — When Fire checks, and what a check tells anyone.** The running server checks five minutes after it
starts and every 24 hours after that, at a random minute within the following hour, while `updates.check` is on
(the default) and the mode is not `managed`. `fire update --check` checks at any time. A check fetches
`latest.json`, and the documents only when the pointer names a sequence above the floor. It carries no
identifier of the machine or the person: no cookie, no id, the fixed `User-Agent: ever-fire`, no version; the
target appears only in the name of a file Fire downloads. No proxy is read from the environment.
Offline, the status says when the last check failed and why; nothing else warns.

**D-F17-37 — What a release must pass, in this order.**

| # | Check | Refused as |
|---|---|---|
| 1 | `latest.json` at most 64 KiB, `product` `ever-fire`, `channel` the one asked for | `RELEASE_CHANNEL_MISMATCH` (25) |
| 2 | `release.json` at most 1 MiB, its SHA-256 the pointer's, a schema version this build reads | `RELEASE_POINTER_MISMATCH`, `RELEASE_SCHEMA_UNKNOWN` (25) |
| 3 | a valid signature by a key trusted for the channel (D-F17-25) | `RELEASE_UNSIGNED`, `RELEASE_KEY_UNTRUSTED`, `RELEASE_SIGNATURE_INVALID` (25) |
| 4 | `sequence` not below the channel's floor (equal passes: the floor may have risen to this very release when it was verified and not applied); equal to the running release's sequence (from `install.json`) is "up to date", not a refusal | `RELEASE_ROLLBACK` (25) |
| 5 | `version` above the running one, unless a downgrade was asked for (D-F17-43) | `RELEASE_DOWNGRADE` (25) |
| 6 | `minimum_os` met by the probe's facts | `MINIMUM_OS` (7) |
| 7 | the files this install's method needs exist for this target | `NO_RELEASE_FOR_TARGET` (26) |
| 8 | for a bundle method, `bundles.json` passes 2–4 and its `release_sha256` is the release's | `BUNDLES_MISMATCH` (25) |
| 9 | each file, while it downloads: no more bytes than listed, then its digest | `SIZE_MISMATCH`, `DIGEST_MISMATCH` (23) |

The floor (`update/trust.json`) rises to a document's sequence as soon as it has passed 1–4, whether or not it is
applied, so an older signed release can never be served to that machine again. A document that fails is
recorded in the status with its reason and is not retried until the pointer changes.

**D-F17-38 — Who decides, per mode.** `config.json`'s `updates.mode` (D-F01-4):

- `ask` (the default): the status and the event `update.available` say so; nothing is downloaded until the
  person applies it (`fire update`, the dashboard, the desktop program).
- `auto_patch`: applied without asking when the major and minor version are the running ones (on `edge` and
  `beta` that is every new build of the same minor), the release does not raise the layout (D-F17-42), the
  channel did not change and the sequence was never refused here. Otherwise as `ask`.
- `managed`: no check and no automatic apply; only `fire update --release <file>` or `--from <dir>`, which a
  controller runs (F19, M8).

Whatever the mode, an update never starts while a run is in progress, waits for approval or waits for a restart
(F12's conflict class through the server, `state_locked` (4) in one-shot): an automatic one waits for the run to
end. An install whose method allows no self-update (D-F17-29) gets the notice and the command that would update
it.

**D-F17-39 — Staging and the preflight.** The files are downloaded into `update/staged/<sequence>/` and checked
(D-F17-37, row 9). Then the staged `fire` is run once with `update preflight --state-dir <root> --expect
<version> <commit> <target>` and a 60-second deadline. It must print its version document with the expected
three fields, open the state root for reading at its layout, read `config.json` and the install manifest, start its
listener on a free loopback port and answer its own status request, and exit 0. Any other outcome is
`PREFLIGHT_FAILED` (25): nothing is swapped, the sequence is recorded as refused. *Reason:* most broken releases —
a program that cannot start on this system, a state root it cannot read — are caught before anything changes.

**D-F17-40 — The swap, per method.** The programs the method lists are first copied to
`update/previous/<running version>/`. Then, per file, in the install's own folder: the new bytes into
`.<name>.<sequence>.new`, flushed, then

- *Linux, macOS:* renamed over the old name — atomic, and a running process keeps the file it started from;
- *Windows:* the old file renamed aside to `.<name>.<old version>.old` (a running program may be renamed, not
  deleted), the new one renamed into place; aside files are deleted at the next start after a commit;
- *an AppImage:* the same as one file; *a `.app`:* the `app_zip` unpacked beside it, its code signature checked
  with `codesign --verify --deep --strict` where the bundle is signed, then the two folders renamed, which is
  atomic on one volume.

A failure part-way renames back what was done and reports `SWAP_FAILED` (1, unexpected). `install.json` and
`installed.txt` are rewritten with the new digests and version. Only one previous release is kept; it is
deleted when the next update commits.

**D-F17-41 — Probation, watched by the release that ran before.** With a registered service, after the swap the
server starts a **watchdog** and stops: the watchdog is the previous release's program
(`update/previous/<version>/fire update watch --sequence <n> --state-dir <root>`), started outside the service so
the service manager does not stop it with the service — `systemd-run --user --collect --unit
ever-fire-update-<n>` on Linux (a new session where there is no user manager), a new session on macOS (the agent
abandons its process group, D-F17-34), a one-time task `\Ever\Fire update <n>` started at once on Windows, so it
is outside the service's job object, run through the previous release's `fire-launch.exe` so no window opens, and
deleted by the watchdog when it ends. Before it stops, the server, which
still holds the lock, writes `update/watch.json`: the sequence, the deadline, and the ids of the services that
were `ready` before the swap. The watchdog:

1. reads `update/watch.json`;
2. restarts the service through the service manager;
3. polls the server's status every two seconds (the port from `lock.json`, the admin token from the root):
   **healthy** is the status answering with the new version and a state other than `error`, and every service
   that was `ready` before being `ready` again — within `updates.health_timeout_seconds` (default 300, a setting
   because a large model can take minutes to load);
4. healthy: it asks the server to commit (`POST /fire/v1/update/commit`), which records `committed` and sends
   `update.applied`;
5. not healthy by the deadline, three exits of the service, or `error`: it stops the service, takes the lock,
   swaps the previous programs back (D-F17-40 reversed), restores the documents of D-F17-42 if they were kept,
   starts the service and checks it the same way. Healthy: `rolled_back`, the event `update.rolled_back` with
   the failed check, and the sequence refused for good — never applied automatically again. Not healthy:
   `rollback_failed`, the previous files left in place, the service left registered, the status `error` with
   `ROLLBACK_FAILED`, and the desktop program's notification (F16).

*Reason:* a release that cannot start must not be the one that decides whether to roll it back. Without a
registered service the preflight is the whole health check; a server started by hand is told to restart, and the
status says `restart_needed`.

**D-F17-42 — A release that raises the layout is applied only when asked, and can be undone.** When the
release's `layout_version` is above the root's, the update is never automatic. Before the swap the root's
top-level documents (`fire.json`, `config.json`, `active.json`, `keys.json`, `ownership.jsonl`, and
`secrets.json` when the file backend keeps one, with its owner-only mode) are copied to
`update/previous/<version>/root/`; a rollback restores them. The copy of `secrets.json` is deleted with the rest
of `update/previous/` when the update commits. Runs, models, the knowledge base and telemetry are
not copied: F01's rule is that a migration changes only top-level documents or adds new folders
(`AR-F01-41`). Additive changes inside a layout need none of this (D-F01-6).

**D-F17-43 — Channels and switching.** `fire.json`'s `channel` is the channel followed; the default is the
build's own. `fire update --channel <c>` sets it (D-F01-6 keeps unknown fields when `fire.json` is rewritten) and
checks that channel. When its newest release is older than the running one nothing is installed; the next
release above the running version is. `--downgrade` installs it now, after a confirmation in a terminal; it is
never automatic and the channel's floor still holds. Trust follows the document's channel (D-F17-25), so a
`stable` build that follows `edge` accepts the `dev` key there and nowhere else.

**D-F17-44 — The helper across an update.** On Windows it sits beside `fire.exe` and is swapped with it. On
Linux and macOS it is at the system's place, owned by root, and an update never touches it: Fire does not elevate
to update itself. When the release's helper differs from the placed one, `fire status` says the helper is from
an older release; when `fire-helper --version --json` reports a `protocol` other than the new Fire's
`HELPER_PROTOCOL`, steps that need it are `ELEVATION_UNAVAILABLE` at plan time with "run the installer with
`--helper` again" (`AR-F04-40`). The protocol rises only when the request changes in a way an older helper
cannot read.

**D-F17-45 — `update/` under the state root** (`AR-F01-40`), written through `fire-state` by the lock holder —
the server, a one-shot `fire update`, or the watchdog once it has stopped the service and taken the lock; while
the new release holds the lock the watchdog only reads, and commits through the server.

| Path | Holds |
|---|---|
| `update/trust.json` | `{ "schema_version", "floors": { "edge": 1204 } }`: the highest sequence verified per channel |
| `update/available.json` | the newest release verified: channel, sequence, version, the document, when, and what applies (`ask`, `auto`, `notice`, `refused` with its reason) |
| `update/history.jsonl` | one line per attempt: `at`, `from`, `to`, `sequence`, `channel`, `trust`, `method`, `outcome` (`committed`, `rolled_back`, `rollback_failed`, `refused`, `preflight_failed`, `cancelled`), `reason` |
| `update/staged/<sequence>/` | downloaded files, deleted after the attempt |
| `update/previous/<version>/` | the programs replaced last, and `root/` when D-F17-42 applied |
| `update/watch.json` | the watchdog's state while a probation runs |
| `update/install.json` | the install manifest of a bundle that may not be written (D-F17-29) |

**D-F17-46 — How it is reached.** The server mounts, under the admin token or a session, with
`api_features` naming `update` (`AR-F12-40`):

| Route | Does |
|---|---|
| `GET /fire/v1/update` | `UpdateStatus`: mode, channel, the running release (version, sequence, trust), the last and next check and the last error, what is available and whether it applies, an update in progress (phase, deadline), the last outcome, the install (method, scope, writable), the helper (placed, protocol, current) |
| `POST /fire/v1/update/check` | `202` an `Operation` of kind `update_check` |
| `POST /fire/v1/update/apply` | body `{ "sequence", "allow_layout"?, "downgrade"? }`; `202` an `Operation` of kind `update`; refused in `managed` mode (`409 conflict` / `UPDATES_MANAGED`) and while a run is in progress |
| `POST /fire/v1/update/channel` | body `{ "channel" }`; `200` the new status |
| `POST /fire/v1/update/commit` | body `{ "sequence" }`; the watchdog's, and refused for any sequence but the one in probation |

Events on `/fire/v1/events`: `update.available`, `update.applying`, `update.applied`, `update.rolled_back`,
`update.failed`. `Status.state` is `updating` from the swap to the commit. The commands (`AR-F15-40`):
`fire update [--check] [--channel <c>] [--yes] [--downgrade] [--release <file> | --from <dir>]
[--update-keys <dir>] [--unsigned] [--events ndjson] [--json]`, `fire install` (D-F17-31), `fire service`
(D-F17-35), `fire uninstall` (D-F17-47). `fire update preflight` and `fire update watch` are internal and absent
from the help. With a server running the commands are its clients; without one they act in one-shot mode under
the lock.

### 9.5 Uninstall

**D-F17-47 — `fire uninstall` takes back what Fire did, then says what is left to remove** (amends
D-F17-18 step 1, which calls this). `fire uninstall [--purge] [--purge-models] [--remove-program] [--yes]
[--json]`:

1. stops the service, so the lock is free; a run in progress is a conflict, and nothing is done;
2. `fire undo --all`, as §8 — a failure stops here and says what is left;
3. unregisters the service;
4. reads the helper's ledger as §8 and says whether the helper may be removed; removing it needs an
   administrator and is left to the script (`--uninstall`, through `sudo`) or the package manager;
5. with `--purge`, after a confirmation (or `--yes`), removes the state root but `models/` and `downloads/`;
   with `--purge-models` those too. Without it the state root is kept and its path printed;
6. the program files: on Linux and macOS, `--remove-program` removes what `install.json` lists and the manifest
   (a running program may remove itself there); on Windows the script's `-Uninstall` or the NSIS uninstaller
   removes them after `fire uninstall` returns, because a running program cannot; a `.app` or an AppImage is
   removed by the person after the desktop program has run steps 1–5; a package by the package manager.

A Linux package's removal leaves every person's state root and runs as they are; the docs tell each person to
run `fire uninstall` first.

### 9.6 Codes

**D-F17-48 — The exit codes this section names** (F15's reserved blocks, D-F15-4). Claimed as D-F04-40
requires: their rows are in F15's table (D-F15-4); `exit.rs`, `docs/cli.md` and `docs/reason-codes.md` gain them
with the code that first returns them (`AR-F15-41`). If another change names one of these numbers first, the
later of the two renumbers before it merges.

| Code | Name | When |
|---|---|---|
| 18 | `update_rolled_back` | the update was applied, failed its health check, and the release before it is serving again |
| 25 | `release_integrity` | a release of Fire was refused: `error.reason` is one of the reasons D-F17-37 marks (25), or `PREFLIGHT_FAILED` |
| 26 | `release_unavailable` | no release could be had: `OFFLINE`, `TIMEOUT`, `HTTP_STATUS`, `CONNECTION_NOT_SECURED`, `TRANSPORT_UNAVAILABLE`, `NO_RELEASE_ON_CHANNEL`, `NO_RELEASE_FOR_TARGET` |
| 48 | `service_failed` | the per-user service could not be registered, started or stopped: `SERVICE_MANAGER_UNAVAILABLE` (no user manager, no graphical session to bootstrap into), `SERVICE_REGISTER_FAILED`, `SERVICE_START_FAILED`, `SERVICE_STOP_TIMEOUT`, `SERVICE_NOT_REGISTERED` |

Reused codes: 7 for `MINIMUM_OS`, `SYSTEM_SERVICE_NOT_BUILT` and an install whose method allows no self-update
(`INSTALL_NOT_UPDATABLE`); 17 for an install folder the person cannot write (`INSTALL_NOT_WRITABLE`, no
elevation is attempted); 47 `conflict` (HTTP 409, F12 D-F12-70) for `UPDATES_MANAGED`, as for any refusal about
the state of things; 23 for a file that is not what the release lists; 4 or F12's
conflict class for a run in progress; 1 for `SWAP_FAILED` and `ROLLBACK_FAILED` (the latter also as the status's
`error`).

### 9.7 Per operating system, and where each claim is proven

**D-F17-49 — Proven where.**

| Claim | Proven by | Its runtime proof needs |
|---|---|---|
| Documents, payloads, signatures, floors, every refusal of D-F17-37 | `fire-update`'s tests with throw-away keys; `xtask`'s tests | — |
| The release published and moved forward per channel | the `publish` job on a push to `develop` (first `edge` release) | — |
| The download mode of `install.sh`, the payload checked with `openssl`, `fire install --no-service` | the `targets` job on Linux x64, against a local server | Linux ARM64 and macOS machines |
| `install.ps1`'s download mode | parsed by PowerShell's own parser on the development machine; never run there | a Windows 10 or 11 machine |
| Unit, property list and task document | pure renderers against fixture files | a Linux desktop session, a Mac, a Windows sign-in |
| Registration, start, stop, status | `RecordingServiceManager` | the same three |
| `fire-launch.exe` | its build for both Windows targets and the import check | a Windows sign-in with no window shown |
| Preflight, swap, rollback | tests in temporary folders with the fake service manager; in the `targets` job an update from one built release to another with `--from` and throw-away keys, and a preflight refused for a program that cannot start | the watchdog under each real service manager |
| Renaming a running program aside on Windows | the swap's tests over a fake file system | a Windows machine |
| Authenticode | job-made certificates and the tools' own verify; on `stage` and `main` the Windows files signed by Ever Co. LTD and verified (D-F17-19) | the prompt naming the publisher on a Windows machine |
| macOS signing | on every run a job-made certificate with the marker of a Developer ID one, over copies of the four programs, checked by `rcodesign` and by `openssl`; Apple's timestamp on one of them when its service answers | the company's certificate in the pipeline's secret store; a Mac, for `codesign --verify --strict` and for both programs running under the hardened runtime |
| macOS notarisation | on every run the reading of the notary service's log and what each channel does after a refusal, with stand-ins | the notary key and Apple's agreements in force; a Mac, for a downloaded program's first start |
| NSIS installer, `.deb`, `.rpm` | built and listed by the pipeline; their file lists read back | a Windows machine; Debian or Ubuntu, Fedora |
| macOS desktop bundle | — | a Mac build machine |

**Acceptance (M7).**

- **A-F17-16** `xtask release-manifest` writes `release.json` with `launcher` entries for the two Windows
  targets and `release.payload.json` equal to the canonical bytes; `xtask bundles-manifest` writes
  `bundles.json` whose `release_sha256` is the release's; both sign and verify with a throw-away key; a byte
  changed in either refuses it.
- **A-F17-17** Given a pointer and documents: each row of D-F17-37 refuses with its code; a signature by an
  unknown key beside a valid one is accepted; a trusted key id whose signature fails refuses even when another
  signature is valid; a `dev` signature is accepted on `edge` and refused on `beta` and `stable`.
- **A-F17-18** A document that passes rows 1–4 raises the floor; an older sequence is then refused with
  `RELEASE_ROLLBACK`; `--from` with `--update-keys` or `--unsigned` never raises it, marks the result
  `development` or `unsigned`, and `--update-keys` or `--unsigned` without `--from` is a usage error; in `ask`
  mode a release whose verification raised the floor to its own sequence is still applied when the person asks,
  and a release equal to the running one is "up to date".
- **A-F17-19** The check sends no header but `User-Agent: ever-fire` and the transport's own, reads no proxy
  variable, and never runs in `managed` mode.
- **A-F17-20** `auto_patch` applies a same-minor release and asks for a new minor, a raised layout, a channel
  switch and a refused sequence; no mode applies during a run in progress.
- **A-F17-21** A staged program that exits non-zero, prints another version, or does not answer in time is
  `PREFLIGHT_FAILED`, and nothing in the install folder changed.
- **A-F17-22** The swap replaces exactly the files the method lists, keeps the previous in `update/previous/`,
  and a failure part-way leaves the folder as it was.
- **A-F17-23** With the fake service manager: a new release that becomes healthy is committed by the watchdog;
  one that never becomes healthy is rolled back, the previous serves again, the exit is 18 and the sequence is
  never applied automatically again; a previous release that fails too gives `ROLLBACK_FAILED`.
- **A-F17-24** A release whose `layout_version` is higher is applied only with `allow_layout`, and a rollback
  restores the top-level documents of D-F17-42 byte for byte (`secrets.json` with its owner-only mode).
- **A-F17-25** The renderers give the unit file, the property list and the task document of D-F17-34 equal to
  their fixtures, the task with priority 5 and the launcher as its program.
- **A-F17-26** `fire install` writes `install.json` with the method, trust and files, creates the root, and on a
  service failure exits 48 with the manifest kept; run twice it changes nothing.
- **A-F17-27** On the Linux x64 package in the pipeline: `install.sh` in download mode from a local server
  installs `fire`, refuses a program changed by one byte and a payload whose signature does not verify, and
  `fire install --no-service` writes the manifest.
- **A-F17-28** In the pipeline: release A installed, release B built from the same commit with another version,
  `fire update --from <B> --update-keys <keys>` swaps and `fire --version` prints B; a release C whose program
  exits at once is refused at preflight and A stays.
- **A-F17-29** `fire uninstall` stops and unregisters the service, runs the undo, keeps the state root without
  `--purge`, keeps `models/` with `--purge` alone, and lists what remains to remove.
- **A-F17-30** `fire service status`, `fire update --check` and `GET /fire/v1/update` agree on one state root.
- **A-F17-31** No step of the pipeline downloads a vendor development kit; `makensis`, `nfpm` and the macOS
  signing tool are pinned by version and SHA-256 (A-F17-7 extended).

### 9.8 Publishing, keys, the update, the service and the packages in detail

Each decision here fixes a choice the text above leaves open, or fits it to the pipeline as it is.

**D-F17-50 — Publishing is the last steps of the `targets` job, and a channel without its key publishes
unsigned.** *Amends* D-F17-24's "a third job": the pipeline's runner has no store that hands one job's files to
the next, so `publish` and the pointer are two steps after every check of `targets`, on a push only (`if:
github.event_name == 'push'`), with `contents: write` on that job alone. Every release the pipeline makes is a
**pre-release** of this repository; publishing a release on `beta` or `stable` is the maintainers' act (F20
D-F20-9). A channel whose key is not in the store — `edge` without `FIRE_RELEASE_KEY_DEV`, `beta` and `stable`
without the release key — is published unsigned with a warning, so the pipeline's path is exercised end to
end; every client refuses it without `--unsigned` (D-F17-25), so this widens no trust. The checkout is full (`fetch-depth: 0`) and a shallow one is refused, because the sequence is the commit
count.

**D-F17-51 — A key file is the PEM form `openssl` reads.** `crates/fire-update/keys/<role>-<name>.pub` is an
Ed25519 `SubjectPublicKeyInfo` in PEM (`BEGIN PUBLIC KEY`), so the one Fire compiles in (`build.rs` reads every
`*.pub`) and the one a stamped shell installer checks a payload with are the same text. `cargo xtask keygen --role
dev|release --name <n> --out <dir> [--seed-file <file>]` writes it and never overwrites one; the seed goes to a file
readable by its owner only, or is printed once. `cargo xtask sign` re-signs a document (the pipeline's own check of
A-F17-16 signs a copy with a key it made). Without a committed `dev-<name>.pub` and its stored seed, no build
trusts any release, and the updater is exercised with `--from` and `--update-keys`.

**D-F17-52 — The last check is a record, `update/check.json`.** `CheckRecord` (`at`, `pointer_sha256`,
`error`) is what the status's `last_check` and `last_error` read, and how "a document that fails is not retried until
the pointer changes" (D-F17-37) is kept: a check whose pointer has the digest of the one whose documents were refused
for integrity answers that refusal without fetching them again. The pointer's type is `ReleasePointer` (D-F01-49).

**D-F17-53 — The refusals the table does not name.** A document over its size, that does not parse, or of a newer
schema: `RELEASE_SCHEMA_UNKNOWN`. A newest release on the channel that is not newer than the running one is not a
refusal for a check: it says so and offers nothing (D-F17-43). `fire install` on a program whose digest is not the
release's: `PROGRAM_NOT_IN_RELEASE` (25); a payload beside the document that is not its canonical form:
`RELEASE_POINTER_MISMATCH`. `--unsigned` accepts a document with no valid signature, never one whose trusted
signature fails (`RELEASE_SIGNATURE_INVALID` stays a refusal). Unknown `minimum_os` facts — no saved machine
profile — pass.

**D-F17-54 — The network path sends no token.** `HostSource` fetches `<base>/<tag>/<file>` from the repository's
release assets with the fixed `User-Agent` and no credential; a release host that needs a token refuses it, so
that path waits for F03's address form for such a download, or for releases served without a token. The update
path is proven with `--from`.

**D-F17-55 — The service runs what survives an update, with the root it was given.** `fire service install`
registers `fire-launch.exe` beside `fire.exe` on Windows (refused with `SERVICE_REGISTER_FAILED` when it is not
there), the `AppImage` file (`$APPIMAGE`, absolute) with `fire` first, else the running program; `--state-dir` is
passed on when the command was given one. The service's managers run the system's tool from its fixed place
(`/usr/bin/systemctl` or `/bin/systemctl`, `/bin/launchctl`, `%SystemRoot%\System32\schtasks.exe`); the task
document is written as UTF-16 into the root's `tmp/` and removed after `/Create`; the launchd user id is the owner of
the home folder (no `unsafe` in `fire-update`). `status` takes the process from the lock the server holds
(`purpose: serve`) and the reason from `logs/serve.log`, and on Linux `linger` from the helper's own reader. `serve
--service` is a hidden flag.

**D-F17-56 — Versions outside the pipeline are `-dev`.** `fire-cli`'s build script stamps `FIRE_BUILD_VERSION`
(set by the pipeline from `cargo xtask version`) or `<workspace version>-dev`; `xtask release-manifest` takes
`--version` and `--layout-version`, lists `fire-launch-<target>.exe` (Windows) and `fire-desktop-<target>` when they
are in `dist/`, and requires only `fire` and `fire-helper` with `--require-all`.

**D-F17-57 — The preflight's listener is its own.** `fire update preflight` (hidden) resolves the root and reads
it at its layout, reads `config.json` and the install manifest, binds a listener on a free loopback port and asks
it once, and prints `{version, commit, target, ready, why?}`; it exits 0 only when `ready` and the version and
target are the ones `--expect` names. It does not start the whole server: the server of the running release holds
the lock and the port, and a second one beside it would prove less than the listener does about the program, and
more about the machine. The caller holds the document to the release's version, its commit (the first twelve
characters) and target (`fire_update::preflight`).

**D-F17-58 — From the command line, the preflight is the whole check.** `fire update` (one-shot, under the lock)
verifies, stages, runs the preflight, keeps the root's documents when the layout rises, swaps and commits; a
server or the service is started again by the person (the command says how). The probation of D-F17-41 — the
watchdog — is the server's, built with the routes (`POST /fire/v1/update/apply` and `/commit`): its state machine
is `fire_update::watch` and is proven over the recording service manager (A-F17-23). A server that holds the
root refuses the one-shot command with `state_locked`, which says to stop it first. Every attempt that does not
commit is a history line, and a sequence refused, failed at preflight or rolled back is never applied
automatically again.

**D-F17-59 — The refusals of applying.** A release that raises the layout without `--allow-layout`:
`LAYOUT_NOT_ALLOWED` (47, `conflict` — the state of things, not the release, is the reason). `--downgrade`
needs `--yes`, the terminal's confirmation of D-F17-43. The swap's aside files (`.<name>.<old version>.old`,
Windows) are removed at the start of the next update, and only the previous release of the last commit is kept
under `update/previous/` (Q-F17-10). An install without a manifest, or a package's: `INSTALL_NOT_UPDATABLE`; a
folder the person cannot write: `INSTALL_NOT_WRITABLE`. The programs a method replaces are `fire` on Linux and
macOS (the helper is the system's, D-F17-44) and `fire.exe`, `fire-helper.exe`, `fire-launch.exe` on Windows; the
`.app` and the `AppImage` swap of D-F17-40 wait for their bundles.

**D-F17-60 — One script per system for both modes.** `install.sh` and `install.ps1` are the package's installer
and the one-line installer at once: beside a `release.json` they install the package as §8 says; alone, stamped by
`cargo xtask stamp-installers --channel <c> --base-url <url> --keys <dir> --out <dir>`, they download (D-F17-30).
`@KEYS@` is the PEM text of every key trusted on the channel (D-F17-51) and `@POLICY@` the polkit action, in
here-documents; the package's script leaves them unread. Both modes place `release.json` (and in download mode its
payload) in `<prefix>/share/ever-fire/` (Windows: the install folder) and run `fire install --method script`;
`fire install`'s exit 48 is a warning there, not a failure. Digests are read from the payload and must agree with
`release.json`. On Windows the scripts rename a running `fire.exe` aside before placing the new one, as the
updater does. `install.ps1` has no Ed25519 tool: it checks digests against the manifest read over HTTPS and
Authenticode on `beta` and `stable`: each program's signature must be valid and its signer's common name exactly
`$Publisher`, Ever Co. LTD (D-F17-19); `-Unsigned`, for testing, says so and goes on. `edge` programs are not
held to it. It is parsed here and never run here. The pipeline publishes
both, stamped, in the tagged release and in the rolling `fire-<channel>`.

**D-F17-61 — What `fire uninstall` does.** A process holding the root for anything but `serve` refuses
(`state_locked`) before anything changes; the service is stopped, the root waited for (30 seconds) and the
registration removed only when the manager is there; `fire undo --all` runs in the same process; the helper is
reported with how many effects its ledger holds open — removing it is the installer's, through `sudo`, or the
package manager's; `--purge` and `--purge-models` need `--yes` (there is no prompt); `--remove-program` removes
what `install.json` lists on Linux and macOS, never on Windows. `--scope system` is `SYSTEM_SERVICE_NOT_BUILT`.
`install.sh --uninstall` and `install.ps1 -Uninstall` run it where they ran `fire undo --all` before (amends
D-F17-18 step 1), and the PowerShell one also removes the aside files of a swap.

**D-F17-62 — The system packages.** `nfpm` 2.48.0, its release archive pinned by version and by the
SHA-256 the release host records for it, builds `ever-fire_<version>_<amd64|arm64>.deb` and
`ever-fire-<version>.<x86_64|aarch64>.rpm` from `packaging/linux/nfpm.yaml` for the two Linux targets: `fire`,
the helper, the polkit action, `release.json` and an `install.json` with `method: package`, `scope: system` and
the release's digests (`cargo xtask package-manifest`), its `trust` the release's own (`verified` when it is
signed, else `unsigned`). No maintainer scripts. Each package's file list is read back (`dpkg-deb -c`,
`rpm2cpio | cpio -t`) and must hold those five paths. The NSIS installer and the AppImage hold F16's desktop
program and are D-F17-82's; `bundles.json` lists the packages, these two and those.

**D-F17-63 — `fire stop` and the watchdog's start.** `fire stop` (F16's `AR-F15-F16-3`) asks the server
that holds the root, through `POST /fire/v1/shutdown` where `api_features` names `shutdown` (F12's
`AR-F12-F16-1`), and waits up to 60 seconds for its lock to be free; with none that answers it exits 40
(`SERVER_NOT_ANSWERING`). `ServiceManager::start_watchdog` starts the previous release's `fire update watch`
outside the service: `systemd-run --user --collect --unit=ever-fire-update-<n>`, a process group of its own under
launchd, and on Windows the one-time task `\Ever\Fire update <n>` — the service's document without its trigger
and its restart, started with `/Run` and deleted by `end_watchdog`. `apply::roll_back` puts back the programs,
the install manifest (kept in `update/previous/<version>/install.json` at the swap) and, when they were kept, the
root's documents; what failed is kept in `update/previous/failed-<version>/`.

**D-F17-64 — The server's update.** The routes of D-F17-46 are in the route table's section `update`
(`GET /fire/v1/update`, `POST …/check`, `…/apply`, `…/channel`, `…/commit`), answered by the `Host`:
`Command::{UpdateCheck, UpdateApply, UpdateChannel, UpdateCommit}`, `OperationKind::{UpdateCheck, Update}`,
`Accepted::Update`, `Host::update_status` and `Host::updating` (which makes `Status.state` `updating` from the swap
to the commit). `fire serve`'s host carries a check as `fire update --check` does and publishes
`update.available` when what it found applies; an apply under its own lock with the compiled-in keys and the
release host, the sequence the person was shown, and — when the install's manifest names a service and the
manager says it is registered — a probation: the previous release's `fire update watch --sequence <n>
--state-dir <root>` is started outside the service (D-F17-63), the phase becomes `probation`, and the server ends
in order through the same flag an interrupt sets. Without a service the phase becomes `restart_needed` and
`update.applied` is sent. The commit is refused (`409`, `UPDATE_NOT_ON_PROBATION`) for any sequence but the one in
`watch.json` or from any program but the release on probation; it writes the `committed` line, ends the
probation and sends `update.applied`. `fire update watch` (hidden) waits until the server of the release before
has ended, then runs `fire_update::watch` with the real service manager, a probe over the local API
(`/fire/v1/status`, `/fire/v1/services`, `/fire/v1/update/commit`) and a put-back that takes the lock once the
service stopped and calls `apply::roll_back`; a rollback writes `rolled_back` (exit 18) or `rollback_failed` (exit
1, `ROLLBACK_FAILED`), and on Windows deletes its one-time task. The server checks by itself five minutes after it
starts, then every 24 hours at a minute of the following hour, while `updates.check` is on and updates are not
managed; `next_check` says when. Every line of `update/history.jsonl` is also an `update` event of local telemetry
(F18 D-F18-5: `outcome`, `from`, `to`, `reason`), written by `records::append_history` under the same lock.

**D-F17-65 — `nfpm` reads a configuration with every value written out.** `nfpm` expands `${…}` in fields such
as `arch` and `version`, but in `contents` only where an entry says `expand: true`; without it, `${FIRE_PROGRAM}`
is read as a file name and the package refused (`Glob failed`). So `packaging/linux/nfpm.yaml` is a
template nfpm never reads: `cargo xtask nfpm-config --release <release.json> --dist <dir> --target <target> --out
<dir>` fills each `${FIRE_…}` (the Debian architecture, the release's version, and absolute paths to `fire`, the
helper, the polkit action, `release.json` and the package's `install.json`, the last two written beside it) as a
YAML single-quoted literal, refuses a name it does not fill or a source that is not there, writes `nfpm.yaml`, and
prints it with the `.deb` and `.rpm` names the bundles document recognises. The pipeline prints the configuration
before nfpm reads it. Amends D-F17-62 (which wrote the manifest with `cargo xtask package-manifest`, still there).

**D-F17-66 — The running release is one release.** `running` in the update document (D-F17-46) describes the
process that answers: its `version` is the process's own, and its `sequence` and `trust` come from the install
manifest of that version — the install's own when it names the version; after a swap, while the process that made
it still runs (`fire update` printing its result, or a server told `restart_needed`), the manifest the swap kept in
`update/previous/<version>/install.json`; otherwise neither is given, rather than another release's. The release
the swap placed is named by `last_outcome` (`to`, `sequence`) and, in a server, by `in_progress`. *Reason:* read
from the install's own manifest after a swap, `running` would pair the process's version with the sequence of the
release the swap placed (A's version, B's sequence); the A-F17-28 step checks A's own sequence there.

**Open questions (M7).**

| # | Question | Default applied |
|---|---|---|
| **Q-F17-8** | Should `auto_patch` become the default once releases are signed? | No: `ask` stays the default; setup and the dashboard offer the switch. |
| **Q-F17-9** | Should the one-line installer offer the helper itself? | No: it prints the command (D-F17-30). A script that asks for an administrator's password unprompted teaches people to type it. |
| **Q-F17-10** | Keep more than one previous release? | One. Rollback needs the last good one; older ones are a reinstall away. |
| **Q-F17-11** | Should health include one real generation through `/v1`, as a run's `VERIFY` does? | No: readiness of what was ready. A generation is a run's business and can take longer than the timeout on a slow machine. |
| **Q-F17-12** | `.dmg` or `.app.zip` for macOS? | The zip until a Mac builds the disk image; the updater reads only the zip. |

**What this section needs from its neighbours.**

- **F01.** *(`AR-F01-40` built: F01 D-F01-49; the pointer's type is `ReleasePointer`, because `kb` has a
  `LatestPointer` of its own.)* `AR-F01-40` `fire-types` gains `BundlesManifest`, `LatestPointer`, `InstallManifest`, `UpdateStatus`,
  the `update/` records of D-F17-45, `ReleaseManifest.layout_version` and `ArtifactKind::Launcher`; `Config`
  gains `updates.check` (default true) and `updates.health_timeout_seconds` (default 300); the layout lists
  `update/` and `logs/serve.log`; `fire.json`'s channel may be rewritten. `AR-F01-41` a layout migration
  changes only top-level documents or adds folders (D-F17-42).
- **F03.** `AR-F03-40` the release-asset source serves Fire's releases too (repository, tag and asset names
  as parameters), including the address form for a release asset that needs a token, which F03 has not built
  yet.
- **F04.** `AR-F04-40` the plan-time check of the helper's protocol (D-F17-44).
- **F12.** `AR-F12-40` the routes, events and status of D-F17-46, and `api_features` `update`.
- **F15.** `AR-F15-40` the commands of D-F17-46; `AR-F15-41` the exit codes of D-F17-48, and F18's 27
  (D-F18-22): their rows are in D-F15-4's table; `exit.rs`, `docs/cli.md` and `docs/reason-codes.md` gain them
  with the code that first returns each.
- **F16.** `AR-F16-40` the desktop program runs `fire install --method desktop` at its first start when no
  install manifest exists, starts and stops the service with `fire service`, restarts itself after `update.applied`,
  notifies on `update.rolled_back` and `ROLLBACK_FAILED`, shows the helper's command (D-F17-33), and never uses
  an updater of its own: one updater for everything. `AR-F16-41` it builds its program for each target and the
  AppImage and `.app` with `fire` and `fire-helper` at D-F17-32's places; the AppImage's entry point runs the
  bundled `fire` with the remaining arguments when its first argument is `fire` (D-F17-34), so a unit can name
  the AppImage file and never its mount folder.
- **F19.** `AR-F19-40` `--updates managed` applies releases with `fire update --release`/`--from`; system-scope
  service registration (plan.md) is built with M8's headless install.

### 9.9 M8 — the system service

The system scope F17 leaves to M8 (D-F17-35), built with F19's headless install (D-F19-20, D-F19-35).
Everything that would touch the machine — registering a system service, creating an account, writing under
`/etc`, `/Library`, `%ProgramData%` or the service registry — goes through a trait whose test double records the
act; the real writers render their files with pure functions tested against fixtures, and call the system's tools
by absolute path with fixed arguments, as D-F17-35 does. **None of them is run on the build machine** (§8's
rule); their runtime proof waits for a test machine.

**D-F17-67 — Three service kinds for system scope.** `ServiceKind` gains `systemd_system`, `launchd_daemon` and
`windows_service` (types first, `AR-F01-42`). The install manifest's `service`, `fire service status` and the
update document name them; a reader of an older build that meets one refuses the manifest as it refuses any
unknown field value, which leaves that build's install `unmanaged` (D-F17-29). `SYSTEM_SERVICE_NOT_BUILT` is no
longer returned (it stays listed as retired in `docs/reason-codes.md`).

**D-F17-68 — The system service, per system.** It runs `fire serve --service --scope system` (D-F17-34's
behaviour: no prompt, the log, the lock waited for, exit 0 on 3/5/6) as the system's administrator account
(F19 D-F19-35), from boot, with the root passed on when the install was given one (`--state-dir`).

| | Linux | macOS | Windows |
|---|---|---|---|
| What | a systemd system unit | a launchd daemon | a Windows service |
| Name, place | `ever-fire.service` in `/etc/systemd/system/`, mode `0644` | `co.ever.fire`, `/Library/LaunchDaemons/co.ever.fire.plist`, mode `0644` | `EverFire`, display name `Ever Fire` |
| Starts | `ExecStart=<absolute path>/fire serve --service --scope system` | `ProgramArguments`: the absolute path, `serve`, `--service`, `--scope`, `system` | `"<dir>\fire-launch.exe" --service-control serve --service --scope system` (D-F17-69) |
| As | root: no `User=` | root: no `UserName` | `LocalSystem` |
| Restarts | `Restart=on-failure`, `RestartSec=10` | `KeepAlive` with `SuccessfulExit` false, `ThrottleInterval` 10 | recovery: restart after 60 s, three times, the count reset after a day; `failureflag 1`, so an exit with a non-zero code counts as a failure, not only a crash |
| Also | `After=` and `Wants=network-online.target`; `WantedBy=multi-user.target` | `RunAtLoad`; `ProcessType` `Interactive`; `AbandonProcessGroup` true (as the agent, D-F17-34) | start `auto` |
| Registered by | `systemctl daemon-reload`, `enable`; `start`, `stop`, `show`; `disable --now` | `launchctl bootstrap system <plist>`; `kickstart`, `kill SIGTERM`, `print`, `bootout system/co.ever.fire` | `sc.exe create`, `failure`, `failureflag`, `description`; `start`, `stop`, `queryex`, `delete` |
| The watchdog (D-F17-63) | `systemd-run --collect --quiet --unit=ever-fire-update-<n>` (the system manager) | a process group of its own, as the agent's | a process started detached: the service control manager does not end a stopped service's other processes |

The unit and the property list are rendered by the same functions as the per-user ones, with the scope as a
parameter, and compared with fixture files; `sc.exe`'s arguments are a pure function too. `systemctl show` and
`launchctl print` are read by the per-user parsers; `sc.exe queryex` by a parser of its own (`STATE`, `PID`,
`WIN32_EXIT_CODE`, `SERVICE_EXIT_CODE`), tested on text. *Reason:* the administrator account, not the dedicated
accounts plan.md recorded, because the service carries a controller's runs and an unprivileged one would meet
`ELEVATION_UNAVAILABLE` on every S3 action (F19 D-F19-35); the engines it starts get an account of their own
(F19 D-F19-59).

**D-F17-69 — On Windows, `fire-launch.exe --service-control` speaks to the service control manager.** A Windows
service must report to the service control manager soon after it is started, and `fire.exe` is a console program
that does not. With `--service-control` as its first argument, `fire-launch.exe` connects to the service control
manager (`StartServiceCtrlDispatcherW`, service name `EverFire`), reports `start pending`, starts the `fire.exe`
beside it by absolute path with the remaining arguments and no window, and reports `running`. On `stop` or
`shutdown` it reports `stop pending`, runs `fire.exe stop --scope system` (D-F17-63) and waits for the server to
end, ending it after 30 seconds if it has not; when `fire.exe` ends by itself, the service ends with it. It
reports `stopped` with the server's exit code as the service-specific code, so the recovery of D-F17-68 sees a
failure. Without `--service-control`, the launcher is unchanged. The calls to the system are in one module of
`fire-launch`, the one place there that allows unsafe code; the order of states is a pure function tested on every
system. *Reason:* the launcher already exists to start `fire.exe` without a window and return its code (D-F17-34);
the protocol is the one thing a service needs beyond that, and keeps `fire.exe` a plain console program.

**D-F17-70 — `fire install --scope system`.** D-F17-31's six steps, at system scope:

- *Who.* A process that is an administrator (root, or an elevated process on Windows,
  `fire_helper::launch::administrator()`); any other is refused before anything changes with exit **6
  `permission_denied`**, reason `SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR`, and the sentence that a machine-wide install
  is made by an administrator.
- *Step 3.* The system root (F01 D-F01-11) is created as F01 D-F01-32 and D-F01-40 make it, and checked as
  D-F01-54 checks it at every open.
- *Between 4 and 5.* The attachment of D-F19-20 when asked; then the engines' account (F19 D-F19-59).
- *Step 5.* The system service of D-F17-68, registered for the installed `fire` (the program in the manifest's
  `dir`; `fire-launch.exe` beside it on Windows, refused with `SERVICE_REGISTER_FAILED` when it is not there) and
  started; `install` returns when the server answers, as D-F17-35 says. `--no-service` skips it.
- *The manifest* says `scope: system` and the service's kind.

**D-F17-71 — `fire service --scope system` and `fire uninstall --scope system`.** `fire service install
[--no-start] | uninstall | start | stop | restart | status` at system scope act on the system service, with
D-F17-70's administrator rule for every sub-command but `status`. `fire uninstall --scope system` is D-F17-47's
order with the system service: stop it, detach (F19 D-F19-28, D-F19-52), `fire undo --all`, unregister it, remove
the engines' account (F19 D-F19-59), report the helper, purge with `--purge`, remove the program with
`--remove-program`. Each step that finds nothing to do says so and goes on.

**D-F17-72 — A system install updates itself when the process can write it** (amends D-F17-29's last column and
D-F17-59). An install made by `script` or `desktop` updates itself when the process that applies the update may
write its folder, whatever the scope: at system scope that is the system service and a controller's command run as
root or administrator; a person's process that cannot write it gets notices, as before. `InstallSummary.writable`
is that check alone. Under `updates: managed` the controller applies a release with `fire update --from|--release
--controller-token-file` while the service is stopped (`fire service stop --scope system`, then `start`), as
D-F17-58 asks of a one-shot update. *Reason:* the only install a controller makes is a system one (F19
D-F19-20), and M8's exit demo updates it.

**D-F17-88 — The machine's service starts only a program an administrator alone could replace.** The system service
runs as root or SYSTEM at every start of the computer, with nobody asked. So `fire install --scope system` and `fire
service install --scope system` look, before they change anything, at the program they would register, and refuse one
that another account could replace: exit **6 `permission_denied`**, reason `SYSTEM_SERVICE_PROGRAM_REPLACEABLE`, with
the file or folder and what to do (the installers' `--prefix /usr/local` or `--prefix /opt/ever-fire`, `-Scope Machine`).

- *Linux, macOS.* D-F17-14's rule for the helper: the file and every folder above it are root's and writable by no group
  and no other account. A link to the program is followed first, and the service is registered with the program's own path.
- *Windows.* `fire.exe` and `fire-launch.exe`, and every folder above them, are no link, are owned by the machine's
  administrators (SYSTEM, the Administrators group, the built-in administrator, Windows' own installer), and let no other
  account write to the file or its folder, or delete, rename or take over what is on the way.
  Object-specific and conditional allow entries count too. Refuse an unreadable access list or an entry whose
  effect Fire does not understand.

With `--no-service` nothing is registered and nothing is asked. A service of one person (D-F17-34) is as before: it runs
as that person. The machine's stand-in records the question, and answers no when its folder holds `program-replaceable`.

**D-F17-73 — The machine's stand-in, for the tests.** In a debug build, the variable `FIRE_TEST_MACHINE` naming a
folder makes every machine-wide act of system scope go to a stand-in kept there, as F12's `FIRE_TEST_OPENER` does
for the opener: the service manager (`register` writes the unit, property list or service arguments — rendered by
the real renderer of this system — under `<folder>/service/` and appends an act to `<folder>/acts.jsonl`; `start`
starts the registered program with its arguments as a detached process; `stop` runs that program's `stop` with
the root; `status` reads the lock), whether the process is an administrator (yes unless the folder holds
`not-administrator`), the system root's access list
(recorded, never set), and the engines' account (recorded). A release build never reads the variable. Every test
of system scope through the built binary runs over it, on every system that builds Fire. When the fake controller
requests a stand-in it also passes the hidden debug-only flag `--require-test-machine` on every invocation.
A build without that flag rejects the arguments. A debug build without the requested stand-in rejects the command
before dispatch. Both refusals are usage errors (exit 2). The controller uses the sibling test build for
stand-in scenarios even when `FIRE_BIN` selects a release for the other scenarios. The explicit real-machine
demo phases use neither the variable for the stand-in nor the guard.
*The engines'
account* (F19 D-F19-61, D-F19-64): `make_engine_account` and `remove_engine_account` with the calls the real system
would have made, whether the account "exists" kept in the folder, and every act of an engine's start at system
scope recorded; no child is started as another user.

**D-F17-74 — Proven where, for system scope.**

| Claim | Proven by | Its runtime proof needs |
|---|---|---|
| The system unit, the daemon's property list, the service's `sc.exe` arguments | pure renderers against fixture files | a Linux machine with systemd, a Mac, a Windows machine |
| Registration, start, stop, status, the watchdog | scripted runners per manager; the machine's stand-in through the built binary | the same three |
| `fire install`, `fire service`, `fire uninstall` at system scope | FC-1 at system scope over the machine's stand-in; the real system root as root in the pipeline's Linux container (`scripts/demo-m8-linux.sh container`, no service manager there) | the Linux exit demo on a machine with systemd (F19 D-F19-60) |
| `fire-launch.exe --service-control` | the state order as a pure function; compiled and linted for both Windows targets | a Windows machine |

**D-F17-75 — System scope in the code.** `fire_update::service::{systemd, launchd}` take the scope
(`Systemd::system`, `Launchd::daemon`); `winsvc.rs` is the Windows service over `sc.exe` (`register_calls`,
`parse_queryex`); `for_scope` and `system_for_this_system` pick the manager; `standin.rs` is the machine's stand-in.
The command line reaches the machine through `fire-cli`'s `machine.rs` (`Machine::{Real, Standin}`), which also
resolves every root (`machine::resolve`, D-F01-54). Three things the text above leaves open: (1) a server started
with nothing configured holds no lock, so `fire stop` cannot find it; the stand-in therefore keeps the id of the
process it started and, after `fire stop`, ends that process through the system's own tool by its fixed place
(`taskkill /F`, `kill -TERM`) and waits until it is gone, as a service manager would, and `status` says it runs
while it does; (2) on Windows a process inherits every inheritable handle of the one that started it, so a server
the stand-in starts holds the pipes of the `fire install` that started it — the fake controller writes a command's
output to files when the stand-in is used, never reads a pipe to its end; (3) `InstallSummary.writable` no longer
depends on the scope (D-F17-72), and the server's probation picks the service of the install's own scope.

### 9.10 The server's update from a folder

*Numbers.* D-F17-76, A-F17-32.

**D-F17-76 — `fire serve --update-source <dir> [--update-keys <dir>]`.** The probation of D-F17-41 is the
server's alone: from the command line the preflight is the whole check, and nothing restarts the service
(D-F17-58). The server's own check and apply read the release host with the keys compiled in (D-F17-64), so
without these flags no release built for a test — a build of the test's own commit, signed with a key the test
made — can go on probation, and the watchdog, its commit and its rollback are proven only over the recording
service manager (A-F17-23). With these two flags the server's checks (`POST /fire/v1/update/check`, and the ones
it makes by itself) and its apply (`POST /fire/v1/update/apply`) read releases from the folder and check them
against the keys there, as `fire update --from <dir> --update-keys <dir>` does: what they apply is marked development and never
raises the floor (D-F17-26). `--update-keys` is accepted only beside `--update-source`. Both are refused with
`--service`, like every other development flag of `fire serve` (D-F12-59): a registered service runs the command
line Fire wrote for it, and a test that wants a service with them gives its unit a drop-in. *Reason:* the nightly
of spec F20 (D-F20-51) holds a real service manager to an update committed and one rolled back. An update from the
command line checks nothing but the preflight — which is what the command line does — and the server, which does
watch, can be handed the test's releases only this way.

- **A-F17-32** (D-F17-76) `fire serve --update-keys <dir>` without `--update-source` is a usage error, and either
  flag with `--service` is one (`crates/fire-cli/tests/serve_host.rs`). On a machine with systemd, a server given
  both, as the service's unit runs it, applies a newer release of the folder through its routes and the watchdog
  commits it once the new program serves, and a release that passes the preflight and cannot serve is rolled back
  and the previous one serves again (spec F20, the nightly's job `service-manager`).

### 9.11 The watchdog serves the install kept with the release before

*Numbers.* D-F17-77, A-F17-33.

**D-F17-77 — The watchdog's install is the manifest kept in `update/previous/<from>/`.** The watchdog of a
probation (D-F17-41) is the previous release's program, started from `update/previous/<from>/`. A command finds
its install beside its program — which on Unix means under `<prefix>/share/ever-fire/` beside a `bin` folder, and
the watchdog's folder is not one — or in the root's `update/install.json`, which a script install at system scope
never writes. Found that way, a watchdog at system scope on Linux finds no manifest, takes the per-user service
manager, and can neither start the new release nor start the one it put back: a good release is recorded
`rollback_failed` half a second after the server ended, and the service is left down. So the watchdog serves the
manifest the swap keeps beside the previous release (`apply.rs` writes it, `apply::roll_back` reads it), and the
history line takes the install's method from it. Only when nothing was kept is the install found as a command
finds its own; and when that finds no manifest either on a root of the whole machine, the watchdog refuses to
choose a service manager — it starts, stops and puts back nothing, ends the probation `rollback_failed`
(`ROLLBACK_FAILED`) and says why in its own log — rather than act on the per-user manager a missing manifest would
mean. *Reason:* the manager is the install's, and a guess that is wrong at system scope stops the service of the
whole machine.

- **A-F17-33** (D-F17-77) A kept manifest of a system install gives the system scope and the install's method; a
  kept manifest of a person's install gives the per-user scope whatever root the watchdog was started on; with no
  manifest kept or found, a system root is refused with `ROLLBACK_FAILED` and a person's root is served as before
  (`commands/update_served.rs`, its tests). On a machine with systemd, a release applied through the server is
  committed by the watchdog and a release that cannot serve is rolled back with the service running again (spec F20,
  the nightly's job `service-manager`).

### 9.12 A rollback is recorded before the previous release starts again

*Numbers.* D-F17-78, A-F17-34.

**D-F17-78 — The watchdog writes `rolled_back` under the lock it puts the previous release back with.** Read in
order, step 5 of D-F17-41 has the watchdog stop the service, take the lock, put the previous programs back, let the
lock go, start the previous release, check it, and only then take the lock again to record the end. But a server
holds the root's lock for as long as it serves (spec F01, D-F01-15), so once the previous release serves the
watchdog cannot take it: it would wait its thirty seconds, end with an error and write nothing — no history line,
and `update/watch.json` left in place, so the root stays on probation of a release that is gone. So the watchdog
writes the end while it still holds the lock it took to put the previous programs back — the history line
`rolled_back` with `UPDATE_ROLLED_BACK`, and the probation ended — and only then starts the previous release and
checks it. When that release does not serve either, the watchdog takes the lock again and appends
`rollback_failed` (`ROLLBACK_FAILED`) after it, so the newest line of the sequence says what is true; it can,
because a release that does not serve holds nothing. A put-back that fails writes no `rolled_back`, and the end is
`rollback_failed`. Every end the watchdog writes — `rolled_back`, and `rollback_failed` whether or not the previous
programs are back — ends the probation (`update/watch.json` removed), so no failed rollback leaves a probation
naming a sequence that nothing watches any more. Two cases stay open and are named here: a previous release that
serves and is still not healthy (its state `error`, or a service that was ready and is not) holds the lock, so its
`rollback_failed` cannot be written and the watchdog's own output says why; and the event `update.rolled_back` of
step 5 is not built — no server runs while the watchdog writes, and the page reads the history from
`GET /fire/v1/update`. The watchdog also prints, in its own output (the journal of its unit under systemd), each
change in what the server's status answered while it waited, and when it put the previous release back.
*Reason:* the lock is the server's while it serves; the watchdog writes while none does.

- **A-F17-34** (D-F17-78) Once the previous programs are back, the history's newest line is `rolled_back` for the
  sequence and the probation has ended, written under the lock the put-back took; a put-back that fails writes
  neither. With the root's lock held by a serving release, the end of a rollback that served needs no lock and
  writes nothing more; a rollback that could not be made — a system root with no manifest — writes
  `rollback_failed` and ends the probation (`commands/update_served.rs`, its tests). On a machine with systemd, the nightly's rollback
  ends with `rolled_back` while the previous release serves (spec F20, the job `service-manager`).

### 9.13 The watchdog finds a server that has not written yet

*Numbers.* D-F17-79, A-F17-35.

**D-F17-79 — The watchdog asks on the holder's port, or else on the port the settings name.** Step 3 of D-F17-41
has the watchdog poll the server's status on "the port from `lock.json`". But a server takes the lock at its first
write and not before (spec F12, D-F12-60), so a release the service has just started, which nobody has written to,
holds no lock and names no port there: asking there alone, the watchdog sees *no server* for the whole probation,
and a release that serves is committed only if its own first write names its port before the deadline, and is
otherwise rolled back. After a put-back the same blindness keeps the previous release from being seen as serving.
So the watchdog asks on the holder's port when a `fire serve` holds the root, and otherwise on the port the root's
settings name (`listen`, 3473 by default) — the one the registered service serves on (`fire service`, D-F17-34)
— and, either way, only a server that proves itself with the root's admin token is believed (D-F15-45). Anything may listen on that port, so what listens is first sent a challenge
alone (`GET /health` with the challenge header, D-F12-75) and must answer with a proof derived from the token; the
token itself goes only to a server that gave one. *Reason:* the lock says who writes, not who serves.

- **A-F17-35** (D-F17-79) With no server holding the root, the watchdog's port is the one the settings name; a lock
  that is not a server's, or this process's own, names none; a listener there that is not Fire's is sent the
  challenge alone — no admin token — and is not believed (`served.rs`, its two tests). On a machine with systemd, the
  watchdog commits a release that serves within seconds of its start, not at the probation's deadline, and sees
  the previous release serve again after a put-back (spec F20, the nightly's job `service-manager`).

### 9.14 The service manager's own count of restarts

*Numbers.* D-F17-80, D-F17-81, A-F17-36, A-F17-37.

**D-F17-80 — The watchdog counts the restarts the service manager records, where it records them.** D-F17-41's
step 5 rolls back after "three exits of the service". If an exit is counted only when one poll sees the service
running and the next does not, most exits are missed: a release that cannot serve and ends at once is seldom seen
running between two polls two seconds apart, and systemd reports a unit waiting to restart it as `activating`,
which reads as running. The count would stay at one, and every such release would run the whole probation,
started by systemd some thirty times in 300 seconds. So the watchdog also reads the service manager's own count of
the restarts it made, where the manager keeps one, from the moment the watchdog starts the service; three
restarts are three exits, and the probation ends there. Per system:

| Manager | Its own count | Read as |
|---|---|---|
| systemd, the system's and a person's | `NRestarts`, the restarts its `Restart=` made (a start by hand may set it back to nought) | `systemctl [--user] show ever-fire.service --property=NRestarts --value` |
| launchd, a daemon and an agent | `runs`, how many times it has run the job | the `runs = <n>` line of `launchctl print <domain>/co.ever.fire` |
| the Windows service control manager | none it exposes: its recovery actions keep a failure count of their own, which neither `sc.exe queryex` nor `sc.exe qfailure` reports | — |
| the task scheduler, a person's on Windows | none: a task's restart on failure is counted nowhere it says | — |

The count is taken from the lowest value seen since the watchdog's start, so a count the manager sets back to
nought, or one already counting when the watchdog started the service, is not miscounted. Where a manager keeps no
count, the watchdog counts the exits its polls see, and a release that ends at once is rolled back at the
probation's deadline (`updates.health_timeout_seconds`, 300 by default): the stated fallback on Windows.
*Reason:* the manager that restarts the program is the one that knows how often it did.

- **A-F17-36** (D-F17-80) Through the recording service manager: a release that never serves while the manager
  counts three restarts is rolled back at the third, long before its deadline, and the reason names the restarts.
  If the release first serves what was ready on the poll that records the third restart, it still rolls back.
  A healthy answer after two restarts can commit. A count that falls back to nought is counted from there.
  With no count kept a release that never serves is rolled back at the
  deadline (`watch.rs`, its tests). systemd's `NRestarts` and launchd's `runs` are read as the count, and
  the Windows managers keep none (`service/systemd.rs`, `launchd.rs`, `winsvc.rs`, `schtasks.rs`, their tests). On a
  machine with systemd, the nightly's release that cannot serve is rolled back within half a minute (spec F20, the
  job `service-manager`).

**D-F17-81 — The probation names the services that were ready before the swap.** D-F17-41 has the server write, in
`update/watch.json`, "the ids of the services that were `ready` before the swap", and the watchdog commit only once
each is ready again. An apply that writes none (`ready: []`) would commit a release that answers with its models
not yet back — or never coming back — as soon as it says its version. So the server hands the apply the instances
its own engines say are `ready` (`GET /fire/v1/services`' words, D-F12-47), and the probation keeps them; from the
command line nothing goes on probation and the list is empty (D-F17-58). The bound stays the probation's,
`updates.health_timeout_seconds`, a setting because a large model can take minutes to load.

- **A-F17-37** (D-F17-81) An apply with a service on probation keeps, in its probation, the services it was handed
  as ready (`apply.rs`, its probation test); the watchdog commits only when each is ready again (`watch.rs`,
  `a_release_that_serves_what_was_ready_is_committed`).

### 9.15 The desktop bundles, as built

*Numbers.* D-F17-82, A-F17-38.

**D-F17-82 — The Windows installer and the AppImage, as built.** D-F17-32 names the bundles; this is how the
pipeline makes them, and what differs from that table.

- **Where.** In the `targets` job, after the packages. The runner keeps no file between jobs (D-F17-62's
  packages are made there for the same reason), so the desktop program's four builds of F16 D-F16-20 are steps of
  that job too, and the bundle takes the `fire` programs that job has just built and signed.
- **One list.** `release.json` lists the desktop program of the four targets as `fire-desktop-<target>[.exe]`,
  kind `desktop`. `cargo xtask release-manifest --require-desktop` refuses a release without the four.
- **Staging.** `cargo xtask desktop-bundle --release <file> --dist <dir> --target <target> --out <dir>` lays out
  one bundle's folder and refuses any program whose size or SHA-256 is not the one `release.json` lists, so a
  bundle holds the release's programs and no other. It prints the bundle's file name, format, version and whether
  the release is signed, which the bundler reads.
- **The Windows installer.** `makensis` builds `Ever-Fire-<version>-<x86_64|aarch64>-setup.exe` from
  `packaging/windows/installer.nsi`: per user, LZMA, no plugin beyond the ones NSIS carries, a warning of
  `makensis` an error. It installs into `install.ps1`'s folder and no other, whatever its command line says.
  It places the files of D-F17-32, `release.payload.json` beside `release.json` (`fire install` refuses a
  payload another release left there) and, beside the desktop program, `WebView2Loader.dll` (below), an icon,
  the licence, the notice and the third-party notices. It writes `installed.txt` in `install.ps1`'s form with
  the files `install.ps1` itself places and no others: the script's uninstall then takes back Fire and leaves
  the app, its entries and the uninstaller, which the system's list of installed apps still removes. It runs
  `fire.exe install --method desktop --release release.json` (48 is said and kept, any other failure ends the
  installer with that code's sentence); on a first install it turns the app's sign-in entry on, and over an
  install it leaves the entry as the person set it; and it registers the application id `co.ever.fire` with a
  Start menu entry and an entry in the system's list of installed apps. Each installer refuses a processor
  other than its own, the x86-64 one an ARM64 computer too. For a release that is not signed it passes
  `--unsigned` and asks first; silent (`/S`), it refuses without `/UNSIGNED`.
- **Its uninstaller.** It removes the install it sits in, and refuses to run from a folder that holds none. It
  refuses while the app is open, then does D-F17-32's steps, keeps a helper whose ledger still holds a change
  (§9.5), and keeps the state root. `fire uninstall` stops the service and waits until no server of the root
  is left (D-F17-83, §9.16); the uninstaller asks first (`fire stop`), and asks again before it removes a
  program, since a program that runs cannot be removed. A server the service started that still runs then,
  `fire.exe serve --service` of its own folder, it ends itself, and no other process: a `fire` command a
  person runs is asked and never ended by force. While one runs, no program is removed, and the uninstaller
  says so and fails. A program it could not remove is named, and the uninstaller and its entry stay to be run
  again. The installer does the same before it replaces an install, through that install's own programs
  (`fire service stop`, then `fire stop`): where their launcher keeps no job of D-F17-83 and leaves the
  server running, the forced end is what ends it. Run silently, the uninstaller copies itself aside and
  returns at once, as NSIS uninstallers do; `uninstall.exe /S _?=<folder>` runs it in place and returns its
  result.
- **`makensis`** is the runner's distribution's own package and not a pinned download: D-F17-5 pins what is
  downloaded. This amends D-F17-32's "a pinned `makensis`".
- **The web view's loader.** A desktop program built for `-windows-gnullvm` imports `WebView2Loader.dll`,
  Microsoft's loader for the system's web-view runtime, which the `webview2-com-sys` crate carries for each
  architecture (F16 D-F16-20). The pipeline takes it from that crate's build output, prints its digest, and the
  installer places it beside the program; the staging refuses a loader built for the other processor. It is in no release document, so the updater replaces the desktop
  program and leaves the loader as installed; a release whose program needs a newer loader is installed with its
  installer. The runtime itself is neither carried nor fetched (F16 Q-F16-5).
- **The AppImage.** `Ever-Fire-<version>-<x86_64|aarch64>.AppImage` is the AppImage runtime of the target's
  architecture — a download, pinned by version and SHA-256 — followed by the staged folder as a squashfs image
  (`mksquashfs`, zstd, owned by root, every time the commit's, so the same files give the same bytes). The
  folder: `AppRun` (`packaging/linux/AppRun`), which runs the bundled `fire` with the remaining arguments when
  its first is `fire` (D-F17-34, D-F17-55) and the desktop program otherwise; `usr/bin/` with the desktop
  program, `fire` and `fire-helper`; `usr/share/ever-fire/release.json`; the desktop entry and icons; the licence
  texts. No WebKitGTK and no GTK (F16 Q-F16-4). F16's bundler is not used: the format is the runtime and an
  image, and the pipeline already holds every file. This amends D-F17-32's "by F16's bundler".
- **Signing.** The desktop programs are signed with the other Windows programs (D-F17-19): by the publisher on
  `stage` and `main`, by nobody on any other build. Each installer, and the uninstaller inside it, is signed the
  same way as it is made, by the same script (`scripts/ci/windows-sign.sh sign`, which the installer's script
  runs through `SIGN_COMMAND`); one that does not verify fails the run. Every run signs a copy of each desktop
  program and of each installer with a certificate made in the job and verifies it, so the path is proven on
  every pull request.
- **Listed and checked.** Both formats are `kind: bundle` in `bundles.json` (`nsis`, `appimage`), under
  `bundles/` of the release. `cargo xtask bundles-manifest --require-desktop` writes no document for a release
  whose four are not all there, and `cargo xtask release-check --only RC-3` reads the release folder — the
  bundles' folder included — against the documents, in the pipeline on every `edge` release.
- **Not built.** The macOS bundle (a Mac and the certificates to sign and notarise it, F16 Q-F16-3). The install at the AppImage's first start (F16's
  `AR-F16-40`): until it is, a person presses **Set up Fire**, which registers the service by the AppImage's own
  path. The desktop program inside the `.deb` and `.rpm` packages, which would give them the web view's
  libraries as dependencies. A person's look at an installed app, on each system.

- **A-F17-38** (D-F17-82) A staged Windows folder and a staged AppImage folder hold exactly the files named
  above, and a program that is not the release's is refused (`xtask`'s `desktop` tests); the installer script and
  the entry point place and start those names (the same tests); a release without its four desktop bundles gets
  no `bundles.json` under `--require-desktop`, and a document that lists the four is valid by the checked-in
  schema (`bundles.rs`); RC-3 holds a bundle in `bundles/` to the document that lists it (`release_check.rs`).
  In the pipeline: each installer is a Windows program that carries NSIS's mark, each AppImage's image is read
  back and holds the seven paths, the x86-64 AppImage run as `<file> --appimage-extract-and-run fire --version`
  says the build's version, and `bundles.json` lists the four.

### 9.16 The per-user service's stop on Windows ends the server

*Numbers.* D-F17-83, D-F17-84, A-F17-39, A-F17-40.

**D-F17-83 — On Windows, what the per-user launcher started ends with it, and a stop asks first.** D-F17-34 stops
the per-user service on Windows with `schtasks.exe /End`, and D-F17-41 counts on "the service's job object". The
task scheduler keeps none that does this: it ends a task by ending the program the task started —
`fire-launch.exe` — and nothing that program started. With `/End` alone, `fire.exe serve --service` would go on
serving after a stop: `fire service stop` and `fire uninstall` would report an end that has not happened, the
script's `-Uninstall` could not remove a `fire.exe` that still runs, and the watchdog's rollback (D-F17-41, step 5)
would put the previous programs back beside a server of the release that failed. So three things hold, and each
stands without the others:

1. *The launcher lives in a job object that ends with it.* Before it starts `fire.exe`, the per-user launcher puts
   itself in a job object of its own that ends its members when its last handle closes
   (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). The launcher holds the only handle and never closes it; the system does
   when the launcher ends — by itself, or ended by the task scheduler, by a sign-out or by a person — and ends
   `fire.exe` and everything `fire.exe` started with it. A program is in the job of the process that starts it, so
   nothing is done to `fire.exe`, and nothing runs between its start and its joining. The watchdog's one-time task
   (D-F17-41) is started by the task scheduler, not by the server, and stays outside. Where the system refuses the
   job, the launcher starts `fire.exe` all the same. With `--service-control` the launcher takes no job: there the
   service control manager asks it to stop, and it ends the server itself (D-F17-69).
2. *The scheduled task's `stop` asks the server to end in order first.* Ending the task ends the server at once: no
   run is cancelled and no engine is given its grace (F12 D-F12-50). So `stop` first runs `fire stop --state-dir
   <root>` — the `fire` that carries out the stop, the way F12 D-F12-131 names for every system and the launcher
   takes at system scope — and waits for it to return. Then it ends the task whatever `fire stop` answered: a
   server that ended (0), none that answers (40) and one that did not end in time (1) are all followed by `/End`,
   which ends what is left. The server asked is the root's: a `fire serve` started by hand that holds the root
   while the service waits for it (D-F17-34) is asked too, as at system scope. With no task registered nobody is
   asked: a `fire serve` somebody started is then not the service's to end. `unregister` ends the task and deletes
   it, and asks nothing: the stop comes before it (D-F17-47).
3. *A stop is believed only when no server of the root is left.* A free lock does not say that the server has
   ended: one that has not written holds none (F12 D-F12-60). So `fire service stop` and step 1 of `fire uninstall`
   (D-F17-47) wait, up to thirty seconds, until no `fire serve` holds the root and none proves itself on the root's
   port (D-F17-84), and refuse otherwise: `fire service stop` with `SERVICE_STOP_TIMEOUT` (48), `fire uninstall`
   with 4 before anything is taken back.

*Reason:* the task scheduler's end is the one act that reaches the service's processes whatever state they are in,
so it must end all of them; the order is asked for first because it costs nothing when the server answers.

**D-F17-84 — `fire stop` asks on the holder's port, or else on the port the settings name.** D-F17-63 has
`fire stop` ask "the server that holds the root". A server takes the lock at its first write and not before (F12
D-F12-60), so one nobody has written through — the service of an install with nothing set up, the desktop
program's own child (F16 D-F16-19) — holds none. Asked for through the lock alone, `fire stop` would answer 40
while that server serves, the launcher at system scope would wait its thirty seconds and end the server
(D-F17-69), and a server with no console could be ended by nothing a person runs. So `fire stop` asks as the
watchdog does (D-F17-79): on the holder's port when a `fire serve` holds the root, and otherwise on the port the
root's settings name (`listen`, 3473 by default). Either way only a server that proves itself with the root's admin
token (F12 D-F12-75) and names `shutdown` is sent the token and asked; what listens there is first sent a challenge
alone. The command then waits, up to 60 seconds, until no `fire serve` holds the root and none proves itself on
that port: a server that held no lock has ended when its port is closed. A `fire serve` started by hand on another
port than the settings name, which has not written, stays out of reach, and is ended where it was started.
*Reason:* the lock says who writes, not who serves.

**D-F17-87 — On Windows the helper takes its libraries from the system folder.** Windows looks for a library a
program names in the program's own folder first. `fire-helper.exe` runs as an administrator, so it states in its load
configuration that the libraries it names are looked for in the system folder alone (`DependentLoadFlags`), and says
the same for those opened while it runs, first thing in `main`. It names no library that is not Windows' own, and
none that hands a call on to another library by name, since that one would be looked for in the usual order: the two
account calls of F19 D-F19-66 are looked up when they are made. The
entry is a symbol both linkers know (`_load_config_used`), so no build asks for it, and it is in the helper's program
alone: what else links the crate is loaded as before.

- **A-F17-42** (D-F17-87) On Windows, with the built helper in a folder that also holds a file under the name of each
  of thirteen system libraries, including `ktmw32.dll` from the registry bindings, none of them a library:
  the helper starts, and ends with 2 for want of a request
  (`fire-helper`, `tests/libraries.rs`). The place of the entry in the structure is held when the program is
  compiled.
- **A-F17-43** (D-F17-88) Access lists as Windows gives them for a drive, the programs' folder and the machine's data
  folder pass or fail as their place asks, and one that names another account, an unknown right or no list at all fails
  (`fire-helper`, `descriptor.rs`). On Windows a program of the system's passes, and one in a folder everybody may change
  does not. On Linux and macOS a program in a folder others may write does not. Through the built binary: both commands
  refuse with 6 and the reason, with no state root made and nothing registered (`tests/controller`).
- **A-F17-39** (D-F17-83) On Windows, with the built launcher placed beside a stand-in `fire.exe` that listens on
  the loopback address and starts a second program that listens too: ending the launcher, as the task scheduler
  ends a task, ends both; and the launcher exits with the code of what it started (`fire-launch`,
  `tests/ends_with_it.rs`). Through the scripted runner, the scheduled task's `stop` runs `fire stop --state-dir
  <root>` and then `/End`, whatever `fire stop` answered, and `/End` alone when it was given no program to ask
  through or no task is registered (`service/schtasks.rs`, its tests). With the recording service manager, the
  first step of `fire uninstall` refuses with 4 and keeps the registration while a server of the root still answers
  after the stop, waits for one that is ending, and stops nothing that is not registered (`commands/uninstall.rs`,
  its tests). On a Windows machine, with the built programs in a folder of their own and a state root of their own:
  after `fire service stop`, and after `fire uninstall`, no `fire.exe` of that folder runs and nothing listens on
  the root's port.
- **A-F17-40** (D-F17-84) With nobody holding the root, the port asked is the one the settings name; a port
  nothing listens on, and a listener that is not Fire's — which is sent the challenge alone — serve nothing
  (`served.rs`, its test). Through the built binary: a `fire serve` on the port the settings name, which holds no
  lock, is ended by `fire stop` — exit 0, nothing listening when the command returns, the server's own exit 0 —
  and a second `fire stop` exits 40 (`fire-cli`, `tests/serve.rs`,
  `stop_ends_a_server_that_holds_no_lock_on_the_port_the_settings_name`).

### 9.17 The macOS programs, signed and notarised from Linux

*Numbers.* D-F17-85, D-F17-86, A-F17-41.

**D-F17-85 — `stable` is signed and notarised or not published; `beta` does what its secrets allow and says what it
could not.** RC-4 asks Apple's signature of `stable` alone, and Apple's side can be shut for reasons no build can mend:
an agreement to accept, a membership to renew, a certificate that ended. `FIRE_MACOS_SIGN` in the workflow names the
rule of the build:

| Build | `FIRE_MACOS_SIGN` | Without the certificate or its password, or with one that has ended | Without the notary key, or when Apple does not notarise |
|---|---|---|---|
| a pull request, a manual test or `develop` | `no` | nothing is signed and no secret is read | the same |
| push to `stage` (`beta`) | `optional` | a warning and the programs stay as the linker made them | signed with a warning and the release goes out |
| push to `main` (`stable`) | `required` | the run stops before the release documents | the run stops before the release documents |

A program that was signed and does not verify stops the run on both, as on Windows: the fault is then the build's.

The test step always runs without Apple credentials. Only the separate release step on the two
named push refs receives them. Before using a signing tool, each invocation verifies its archive
in a fresh private directory and ignores any previous runner cache. Tool output from an actual
notary submission stays in that directory. The job reports the result without the raw log.

The pipeline must make Apple credentials available only to pushes to the release branches. A pull
request, a manual test or a `develop` build must not be able to read them.

*Reason:* `beta` signs as soon as it can, and not only `stable`, because the hardened runtime and Apple's own check are
better met first by a `beta`. It does not wait for Apple's account, because a `beta` whose Windows and Linux programs
are ready would be held back by a matter of contracts, and an unsigned macOS program on `beta` is what RC-4 allows.
With a valid certificate, an outage of Apple's timestamp service, or of the page its root certificate comes from, stops
both: nothing has been published, and the run is started again.

**D-F17-86 — How it is signed, and what the notarisation covers.** `scripts/ci/macos-sign.sh`, after the Windows step
and before the release documents and the packages, which take their digests and files from the signed programs.

1. *The identifiers are fixed.* `co.ever.fire.cli` for `fire` and `co.ever.fire.helper` for `fire-helper`, on both
   processors. macOS knows a program from one version to the next by its identifier and its team, so they never change
   once released.
2. *The `.p12` file is opened by `openssl`*, not by `rcodesign`, which reads only the older form of such a file. Both
   the form a Mac's keychain writes and the one a current `openssl` writes are accepted, and both are opened on every
   run. The file holds the Developer ID Application certificate with its key and no second identity.
3. *Two programs check the signature.* `rcodesign verify` holds every page of the program to the digest its signature
   lists. `openssl` verifies the signature over the code directory and the chain to the pinned Apple root
   without using the system trust store. The leaf must carry the critical Developer ID Application
   marker. The signer's name, the team, the identifier,
   the hardened runtime and the timestamp must all be there, and no entitlement.
4. *`rcodesign` runs without the runner's settings.* It would take `RCODESIGN_*` as its own configuration, and `AWS_*`
   and `~/.aws` for the upload to the notary service, in place of what Apple's answer says.
5. *One zip of the four programs is sent to the notary service*, which takes no bare program. The service makes a
   ticket for every program it finds inside, by the program's **code hash** and not by its file or its archive. So the
   ticket covers the same program in a package, as a file of the release, and where it is installed; the zip is never
   published. The step reads the service's log and fails the notarisation when a program's code hash is not in it.

**What a person sees.** Apple's tool can attach ("staple") a ticket to an app, a disk image or an installer package,
and not to a bare program. So the two programs carry their signature and not the ticket, and macOS asks Apple for it
online:

- installed with the one-line installer, or updated by Fire: a file fetched by `curl` or written by Fire has no
  quarantine mark, and macOS does not ask for a notarisation before it runs;
- a package downloaded with a browser: the mark is there, and at the first start macOS looks the ticket up. With a
  network it finds it. Without one it cannot, and the first start is refused until the computer is online once;
- an unsigned `beta` downloaded with a browser: macOS refuses it until the person allows it in the system's settings.

The desktop app, once a Mac builds it, carries its ticket and needs no network for this (D-F17-32). `install.sh` does
not ask `codesign` yet (D-F17-30, step 3).

- **A-F17-41** (D-F17-85, D-F17-86) `macos-sign.sh check`, on every run, over copies of the four programs: each is
  refused before it is signed and verifies after. A changed byte, another signer, another root, a leaf missing
  the Developer ID marker, a signature without
  the hardened runtime and one without the timestamp asked for are refused; a notary log that refuses the programs or
  leaves one out is not taken for a notarisation; without the certificate, or with one that has ended, a build of
  `main` stops and one of `stage` goes on with its programs unchanged; and without the notary key or the notarisation
  a build of `main` stops, while one of `stage` goes on after a refusal. `xtask`'s test holds RC-4's sentence to the
  same difference between the two channels.
