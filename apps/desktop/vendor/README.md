# Patched copies of upstream crates

Two plugins of the [Tauri plugins workspace](https://github.com/tauri-apps/plugins-workspace), used
under their own licence (Apache-2.0 or MIT, in each folder). `../Cargo.toml` puts them in place of
the published crates.

| Folder | Published version |
|---|---|
| `tauri-plugin-notification` | 2.8.1 |
| `tauri-plugin-single-instance` | 2.5.5 |

**Why.** Both ask for `zbus` 5, and no 5.x release has the fix for
[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724). The fix is in 6.9.

**What differs from the published crates.**

- `Cargo.toml` asks for `zbus` 6.9.
- The D-Bus calls (`src/desktop.rs`, `src/platform_impl/linux.rs`, `tests/dbus_errors.rs`) use the
  async interface through `zbus::block_on`, because `zbus` 6 has no blocking one. The notification
  plugin takes `futures-lite` for it. Nothing outside Linux and the BSDs changes.
- What Fire does not build is left out: the Android and iOS projects, the lock, the changelog and
  the security policy.

**When they go.** When both plugins have a release that asks for `zbus` 6.9 or later, delete this
folder, the `[patch.crates-io]` lines and the `exclude` line in `../Cargo.toml`. Until then, check
each new release of the two plugins for fixes to bring here: no advisory check reports on a copy.

**Tests.** The pipeline builds these copies but does not run their tests. After a change, run them on
Linux in each folder: `dbus-run-session -- cargo test -- --include-ignored --skip second_instance`.
