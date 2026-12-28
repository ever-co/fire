# F17 — plan

How [spec.md](spec.md) is built in M0.

## The workflow, `.github/workflows/ci.yml`

- `name: ci`. Triggers: `pull_request` and `push` on `develop`, `stage`, `main`; pushes that touch only `docs/**`,
  `apps/docs/**` or `.deploy/docker/docs/**` are skipped; `workflow_dispatch`.
- `concurrency` per ref, a newer run cancels an older one. `permissions: contents: read`.
- It is executed on the project's own runners, by a runner that understands the workflow format, on
  linux/amd64. The hosted runners of the code host stay off for this repository.

### Job `rust`

| Step | Command |
|---|---|
| toolchain | Rust 1.99 with `clippy` and `rustfmt` |
| cache | the compilation cache action |
| fmt | `cargo fmt --all -- --check` |
| clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| test | `cargo test --workspace --locked` |
| schema drift | `cargo test -p fire-types --test schema_drift` (already compiled; a named step so a drift is visible as such) |
| deny | licences, bans, sources, advisories against `deny.toml` |

### Job `targets`

One step per target so a failure names its target.

| Target | Linker | Notes |
|---|---|---|
| `x86_64-unknown-linux-gnu` | zig, through `cargo zigbuild --target x86_64-unknown-linux-gnu.2.35` | glibc floor 2.35 |
| `aarch64-unknown-linux-gnu` | zig, `…aarch64-unknown-linux-gnu.2.35` | glibc floor 2.35 |
| `aarch64-apple-darwin` | zig, `cargo zigbuild` | `MACOSX_DEPLOYMENT_TARGET=14.0`; no development kit, zig's own system-library stubs |
| `x86_64-apple-darwin` | zig, `cargo zigbuild` | same |
| `x86_64-pc-windows-gnullvm` | `x86_64-w64-mingw32-clang` from LLVM MinGW | `-C target-feature=+crt-static`, so the unwinder is linked in |
| `aarch64-pc-windows-gnullvm` | `aarch64-w64-mingw32-clang` from LLVM MinGW | same |

After the builds: copy each binary to `dist/` under its name from D-F17-1; print `file` and `sha256sum`; check
the highest `GLIBC_` symbol version of the two Linux binaries with `llvm-readelf`; list the imported libraries of
the two Windows binaries with `llvm-objdump` and fail on a toolchain runtime library; run the Linux x86-64
binary; write and print `dist/release.json`.

### Pinned tools

| Tool | Version | File | SHA-256 |
|---|---|---|---|
| zig | 0.17.0 | `zig-x86_64-linux-0.17.0.tar.xz` | `1cbe9df9f27e6b78d14ccbca43b6703a404ef79ef1c463de901d7f088d4e2026` |
| cargo-zigbuild | 0.24.1 | `cargo-zigbuild-x86_64-unknown-linux-musl.tar.xz` | `f09b180a517af0e4dd4bffc921bb88e5ab705452a9dd948c61e489b3020c68c2` |
| LLVM MinGW | 20261104 | `llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64.tar.xz` | `919380403de87dca3c581c2053230cd298af5e891286628ba0613b7fed370926` |

The zig version is the one the zig-based build tool is tested against at that release. The hashes are the ones
published by each project for the file. A version bump changes version and hash together, in one commit.

Actions are pinned by commit, with the version in a comment, using the same pins as the sibling Ever repository
for the same actions.

## `crates/xtask`

A workspace member that is never shipped (`publish = false`, not part of any bundle).

| Command | Does |
|---|---|
| `cargo xtask release-manifest --dist <dir> --channel <c> --commit <sha> --sequence <n> [--version <v>] [--built-at <rfc3339>] [--out <file>]` | finds `fire-<target>[.exe]` files in `<dir>`, computes size and SHA-256, writes the `ReleaseManifest` (default `<dir>/release.json`), and fails if a file's target is not one of the six |
| `cargo xtask release-manifest … --require-all` | additionally fails unless all six targets are present (used by the pipeline) |

Third-party crates: `sha2` for the hash and `serde_json`. After writing, the tool reads the file back as the
typed manifest. The alias `cargo xtask` is defined in `.cargo/config.toml`.

## `deny.toml`

Same policy as the sibling Ever repository: an allow-list of permissive licences (MIT, Apache-2.0, Apache-2.0
with the LLVM exception, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, Unlicense), exceptions only per
crate with a reason, unknown registries and git sources denied, yanked crates denied, wildcard versions denied
except for path dependencies.

## M4 — the helper shipped (spec §8)

| Where | What |
|---|---|
| `.github/workflows/ci.yml`, job `targets` | each build step `-p fire-cli -p fire-helper`; the helper copied, typed, floor- and import-checked; the signing steps of D-F17-19 (with the job's own certificate on every run); `xtask package` for the six targets; `install.sh` exercised on the Linux x86-64 package |
| `crates/xtask/src/manifest.rs` | `fire-helper-<target>` as `kind: helper`; `--require-all` for both kinds; `--sign-key-env` |
| `crates/xtask/src/package.rs` | the archives: `tar` + `flate2` for `.tar.gz`, a small writer over `flate2` and `crc32fast` for `.zip` |
| `packaging/` | `install.sh`, `install.ps1`, `linux/co.ever.fire.helper.policy.in` |
| `crates/fire-cli/src/system.rs` | the lookup of D-F17-13 and the check of D-F17-14 (the rule a pure function over owner, mode and kind, so it is tested on every system) |
| `crates/fire-helper` | `--open` in `main.rs` over `Ledger::open`; `linger_note` |

Order: the spec, with F04 §14 and F02 §9; then the helper shipped (code, workflow, packaging, docs).

## Later (M7)

`packaging/` holds the installers and bundle definitions; `crates/fire-update` the updater; the release job is a
second workflow that runs only on `stage` and `main` and is the only one with access to signing keys.

*Superseded by the M7 section below:* the release is a third job of the same workflow (`publish`), and it runs on
pushes to `develop` too, where only the `dev` key signs (spec D-F17-24, D-F17-25).

## M7 — ship (spec §9)

### Where the code goes

| Where | What |
|---|---|
| `crates/fire-update/src/manifest.rs` | parse and verify `latest.json`, `release.json`, `bundles.json` (D-F17-22, D-F17-37); canonical bytes shared with `xtask` (one function, in `fire-types` or here, used by both) |
| `crates/fire-update/src/trust.rs`, `keys/` | the compiled-in keys per role (D-F17-25), `--update-keys` (D-F17-26), `update/trust.json` floors |
| `crates/fire-update/src/source.rs` | `ReleaseSource`: the release-asset source over `fire-net` (F03's, `AR-F03-40`) and the local folder of `--from` |
| `crates/fire-update/src/check.rs` | the schedule (D-F17-36), the decision per mode (D-F17-38), `available.json` |
| `crates/fire-update/src/stage.rs`, `preflight.rs` | download with cap and digest into `update/staged/`; the preflight run with its deadline (D-F17-39) |
| `crates/fire-update/src/swap.rs` | per method and system (D-F17-40), over a small `Files` trait so the Windows rename-aside rule is tested on every system; `update/previous/` and the root snapshot (D-F17-42) |
| `crates/fire-update/src/watch.rs` | the watchdog's state machine (D-F17-41) over `ServiceManager` and a `StatusClient` trait; history lines |
| `crates/fire-update/src/install.rs` | `install.json` (D-F17-29), finding it from the program's path, `fire install` (D-F17-31) |
| `crates/fire-update/src/service/` | `mod.rs` the `ServiceManager` trait and `RecordingServiceManager`; `systemd.rs`, `launchd.rs`, `schtasks.rs`: a pure renderer each and the runner that calls the system's tool by absolute path with fixed arguments (D-F17-34, D-F17-35); the scheduled task's `stop` runs `fire stop` before `/End` (D-F17-83) |
| `crates/fire-update/src/uninstall.rs` | the order of D-F17-47 |
| `crates/fire-launch` | the Windows launcher: `#![windows_subsystem = "windows"]`, starts the `fire.exe` beside it with `CREATE_NO_WINDOW`, waits, returns its code; `contain.rs` puts it in a job object that ends `fire.exe` with it (D-F17-83); on other systems a `main` that exits 2 so the workspace builds everywhere |
| `crates/fire-cli` | `fire install`, `fire update`, `fire uninstall`, `fire service`; `serve --service` (lock waited for, exit 0 on 3/5/6); the exit codes of D-F17-48 |
| `crates/fire-server` | the routes and events of D-F17-46; the daily check; starting the watchdog |
| `crates/xtask` | `release-manifest` with `launcher` and `desktop` kinds, `layout_version` and the payload; `bundles-manifest`; `keygen` (an Ed25519 pair: the seed printed once for the secret store, the public half written as `<role>-<name>.pub`); `stamp-installers` (channel, base address, keys, policy into the two scripts) |
| `packaging/install.sh`, `install.ps1` | the download mode (D-F17-30); `--uninstall` / `-Uninstall` call `fire uninstall` (D-F17-47) |
| `packaging/windows/installer.nsi` | the per-user NSIS installer and uninstaller (D-F17-32) |
| `packaging/linux/nfpm.yaml` | the `.deb` and `.rpm` (D-F17-32) |
| `.github/workflows/ci.yml` | `targets`: `-p fire-launch` in the two Windows steps; the `dev` key signs on `develop`; the macOS signing step; `bundles-manifest`; the install and update tests of A-F17-27 and A-F17-28. A new job `publish` (push only, after `targets`) |
| `docs/installing.md`, new `docs/updates.md`, `docs/cli.md`, `docs/reason-codes.md` | what a person sees, with the code that changes it |

Dependencies: `ed25519-dalek` and `sha2` are already in the workspace (`xtask`); `fire-update` adds nothing that
needs a vendor kit. The service runners call `systemctl`, `systemd-run`, `launchctl` and `schtasks.exe` by
absolute path (`/usr/bin`, `/bin`, `%SystemRoot%\System32`), never through `PATH`.

### Pinned tools added to the pipeline

| Tool | Use | Licence | Pinned |
|---|---|---|---|
| `makensis` (NSIS) | the Windows installer | zlib | version and SHA-256, where the workflow adds it |
| `nfpm` | `.deb` and `.rpm` | MIT | the same |
| `rcodesign` (the `apple-codesign` project) | Developer ID signatures for the macOS programs, and their notarisation, from Linux (D-F17-27, D-F17-86) | MPL-2.0 (a build tool; nothing of it is linked into Fire) | 0.29.0, the project's newest release, `apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz`, `dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002` (the release's `SHA256SUMS`) |
| Apple Root CA | the root `openssl` holds the Developer ID signature to | a public certificate | `b0b1730ecbc7ff4505142c49f1295e6eda6bcaed7e2c68c5be91b5a11001f024`, its SHA-256 fingerprint (`AppleIncRootCertificate.cer`, from Apple's certificate authority page) |
| `jsign` | Authenticode for the Windows programs and `install.ps1` (D-F17-19), through Azure Trusted Signing | Apache-2.0 (a build tool) | 7.6, `jsign-7.6.jar`, `6cf58aa080e7ff82656f320cff8d4a3bff30408df8766806dcba3740dd839fa5` (the digest the release host records) |
| Eclipse Temurin JRE | the Java runtime `jsign` runs on, in the job only | GPL-2.0 with the Classpath Exception (a build tool; nothing of it is linked into or shipped with Fire) | 27.0.1.1+4, `OpenJDK27U-jre_x64_linux_hotspot_27.0.1.1_4.tar.gz`, `9e15835ca3451a0089aac2c3667c009bc2743b9cb15030a14c6f5ec05f8d5aaf` (Adoptium's published digest) |
| `osslsigncode` | verifies every signed file: its signature, its signer, its timestamp, and the revocation lists its certificates name | GPL-3.0 (a build tool) | 2.16, `osslsigncode-2.16-linux-amd64.tar.gz` (the project's own static build), `109c711ac07fc2ce1e3756d6247d92bbf23e55c4aa809a4b34cca3c4f2913fc6` (the digest the release host records and the release's `SHA256SUMS.txt`). Not the distribution's 2.8: it cannot read the timestamp service's tokens, which carry no signing time, and fails every file |
| Microsoft Identity Verification Root Certificate Authority 2020 | the root `osslsigncode verify` holds the publisher's signature and its timestamp to | a public certificate | `5367f20c7ade0e2bca790915056d086b720c33c1fa2a2661acf787e3292e1270`, its SHA-256 fingerprint (SHA-1 `f40042e2e5f7e8ef8189fed15519aece42c3bfa2`, as Windows' own root store holds it) |

The versions and digests are the `targets` job's `JSIGN_*`, `JRE_*`, `OSSLSIGNCODE_*`, `SIGNING_ROOT_SHA256`,
`APPLE_CODESIGN_*` and `APPLE_ROOT_SHA256`; a bump changes the job and this table in one commit. `openssl`, which
converts the roots, opens the macOS `.p12` file, verifies the macOS signatures and makes the job's own certificates,
comes from the runner's own distribution.

### System scope (built in M8 with F19)

Recorded so M8 starts from a decision: a Windows service `EverFire` under the virtual account
`NT SERVICE\EverFire`, registered through the service control manager by an elevated installer; a systemd system
unit `ever-fire.service` with `User=ever-fire`, `StateDirectory=ever-fire` (D-F01-11's `/var/lib/ever-fire`);
a launchd daemon `co.ever.fire` in `/Library/LaunchDaemons/` running as `_everfire`. Each runs
`fire serve --service --scope system`.

*As decided in M8* (spec §9.9): the service runs as the administrator account (`LocalSystem`, root), because it
carries a controller's runs (F19 D-F19-35); the dedicated accounts are the engines' (F19 D-F19-59), not the
service's. Code: `crates/fire-update/src/service/{systemd,launchd}.rs` take the scope; `winsvc.rs` renders and runs
`sc.exe`; `standin.rs` is the machine's stand-in (D-F17-73); `crates/fire-launch/src/control.rs` speaks to the
service control manager (D-F17-69).

### Order of work

1. Types first, under F01 (`AR-F01-40`, with F18's types).
2. `fire-update` verification, trust and sources; `fire update --check` and `--from` without a swap;
   `xtask` payload, `bundles-manifest`, `keygen`. A maintainer creates the `dev` key and stores it.
3. `publish` job; the first `edge` release; the pointer moved.
4. `ServiceManager`, the renderers, `fire-launch`, `fire service`, `fire install`, `serve --service`.
5. Staging, preflight, swap, watchdog, rollback; the routes and events; the pipeline's update test.
6. The one-line installers' download mode and their pipeline test.
7. `fire uninstall`; the scripts call it.
8. Bundles: NSIS and `nfpm` in the pipeline; AppImage with F16; macOS signing step; macOS desktop when a Mac
   exists.
9. The per-user service's stop on Windows (spec §9.16): the launcher's job object and the scheduled task's `stop`
   through `fire stop` (D-F17-83); `fire stop` on the port the settings name (D-F17-84); `fire service stop` and
   the first step of `fire uninstall` wait until no server of the root answers. Its Windows run is A-F17-39's last
   sentence.

Steps 2–3 and 4 can be built side by side (they share only the types); 5 needs 2 and 4.

### Risks

| Risk | What is done about it |
|---|---|
| A release key's compromise is code on every machine that updates | the release maintainers hold it; `dev` signs only `edge`; rotation by a next key; anti-rollback floors; the preflight and watchdog do not help here and are not claimed to |
| Windows behaviour the build machine may not show: renaming a running program, a task's job object, the task's priority | the rules are written from the documented behaviour and tested over fakes; each is a line of the Windows test machine's checklist |
| A health check that fails a slow but good release (a large model loading) | the timeout is a setting; the check is readiness of what was ready, not a speed |
| Release assets that need a token cannot be fetched with a plain address | the update path is built and tested on `--from`; the network path waits for F03's address form for such a download, or for releases served without a token |
| The macOS desktop program needs a Mac to build | the command-line programs and their signing are complete without it; the bundle waits for a Mac |
| Two updaters fighting (the desktop framework has its own) | F16 is asked to keep it off (`AR-F16-40`) |
| `systemd-run --user` or a graphical launchd domain missing (a server over SSH) | the service manager reports `SERVICE_MANAGER_UNAVAILABLE`; the install works from a terminal; lingering is offered where it applies |
