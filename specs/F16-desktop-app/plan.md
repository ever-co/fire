# F16 — Desktop app: plan

How [spec.md](spec.md) is built. M7 only. The shell is small and most of what it decides is in a crate that
needs no display, so the order below proves the decisions first, on any machine, and the program around them
after.

## 1. Layout

```text
apps/desktop/
  Cargo.toml              [workspace] members = ["shell-core", "shell"]; its own Cargo.lock (D-F16-2)
  deny.toml               the root's rules, for this workspace
  shell-core/             no Tauri, no operating system, #![forbid(unsafe_code)]
    src/lib.rs
    src/state.rs          D-F16-4: what `fire` said -> the shell's state, the window's content, the tray form
    src/fire.rs           D-F16-3: the `Fire` trait (run a sub-command, read its JSON and exit code) and the
                          documents of `fire service status` and `fire open --no-browser`
    src/handoff.rs        D-F16-5: when the window gets a new launch address; never what the address is
    src/documents.rs      D-F16-1: the shell's view of `Status` and of the stream's own events (they are
                          fire-server's, not linked), unknown words kept as text, held to the OpenAPI document
    src/session.rs        D-F16-6: the shell's read-only session over fire_net::loopback; the three routes
    src/stream.rs         the event-stream reader (A-F13-7's cases)
    src/navigation.rs     D-F16-8: the one function that decides every navigation and new window
    src/tray.rs           D-F16-10, D-F16-11: the tray's form, tooltip and menu as data
    src/notify.rs         D-F16-12: transitions -> notifications, once
    src/sign_in.rs        D-F16-15: the three entries as text, and the `Entry` trait
    src/relaunch.rs       D-F16-16: the relaunch rule and its guard
    src/child.rs          D-F16-19: the child mode's start and end
    src/words.rs          D-F16-23: every sentence of the tray and the notifications
    src/fakes.rs          the recording fakes every test uses (behind a test feature)
    tests/                one file per decision; the fixtures of the sign-in entries
  shell/                  the Tauri program: thin implementations of shell-core's traits
    build.rs              tauri-build
    tauri.conf.json       identifier co.ever.fire, product name "Ever Fire", one hidden window, no global
                          Tauri object, the content-security policy of D-F16-22, devtools off in release
    capabilities/
      shell-pages.json    the local commands of D-F16-9, for the shell's own pages only
    src/main.rs           arguments (--background, --open-at-sign-in on|off, --relaunched-for, --dev-root,
                          --fire, --version), the single instance, the run loop
    src/window.rs         the window, the navigation hook calling shell-core::navigation, the new-window hook
    src/tray.rs           draws shell-core::tray's model
    src/notify.rs         the notification plugin behind shell-core's `Notifier`
    src/runner.rs         std::process::Command for `fire`, with no console window on Windows
    src/entry_*.rs        the sign-in entry writer per system (registry, file, file)
    src/commands.rs       the argument-free commands and first-state handshake
    icons/                the icon and the four tray forms (Q-F16-6)
  ui/                     the shell's own pages (D-F16-22): package ever-fire-desktop-ui
    package.json  vite.config.ts  index.html
    src/ (NotSetUp, Stopped, NotAnswering, Problem, About; i18n/en-GB.ts)
```

The root `Cargo.toml` gains `exclude = ["apps/desktop"]`; `pnpm-workspace.yaml` gains `apps/desktop/ui`.

## 2. The traits `shell-core` owns

| Trait | Real implementation (in `shell`) | Fake (in tests) |
|---|---|---|
| `Fire` | runs the `fire` beside the shell | answers from recorded `fire` outputs and exit codes, and records each call |
| `Loopback` | `fire_net::loopback` | F03's loopback test server, scripted |
| `Clock` | the system's | a clock a test moves |
| `Tray`, `Window`, `Notifier` | Tauri's | record what they were told to show |
| `Entry` | the registry value, the autostart file, the launch agent | a map in memory |
| `Platform` | asks whether a tray host answers, whether the web view can start | answers as the test says |

No test of `shell-core` waits for a length of time: every wait is on the fake clock or an event of a fake.

## 3. Order of work

| Step | What | Proven where | Waits on |
|---|---|---|---|
| 1 | the workspace, `exclude`, `deny.toml`; `shell-core` with `state`, `fire`, `navigation`, `tray`, `words`, the fakes; their tests | Windows x64 and the pipeline's `rust`-like step of the `desktop` job | — |
| 2 | `session`, `stream`, `handoff`, `notify`, `relaunch`, `child`, `sign_in` with their tests | Windows x64 | `AR-F15-F16-1` … `-3`, `AR-F12-F16-1`, `-2` for the real documents (the fakes follow the proposals until then) |
| 3 | the Tauri program: window, hooks, tray, notifications, runner, entries, commands; the shell's pages | built for Windows x64 (its own target folder), run in development mode | Tauri's crates fetched once |
| 4 | the `desktop` job: Linux x64 and ARM64 in the container of D-F16-20; Windows x64 and ARM64 with LLVM MinGW | the pipeline | F17, for the job's place in `ci.yml` (`AR-F17-F16-5`) |
| 5 | the exit demo in development mode on Windows x64; `docs/desktop.md` | Windows x64 | F14's pages for the half that shows them |
| 6 | the bundle, the service, signing and the update (F17's code, F16's checks) | the pipeline for the build; test machines for the runs | F17's M7 code; test machines; Q-F16-3 |

## 4. Building on Windows

Building Tauri for Windows x64 needs what its crates carry, and running it needs the WebView2 runtime, which the
build never installs. The target folder is `apps/desktop/target`. If the web view is missing, the program's runs
move to a test machine and the core's tests still run.

## 5. Risks

| Risk | What is done about it |
|---|---|
| A crate of the Windows web view's path needs Microsoft's kit to link on the `gnullvm` targets | found by the first Windows build of the `desktop` job; then the crate is changed, or the Windows shell is built on a Windows machine, and D-F16-20's row says which (D-F17-4) |
| The Linux ARM64 container cannot hold the WebKitGTK development packages at the glibc floor | build Linux ARM64 on a native ARM64 runner when the pipeline has one; until then the row says not built |
| No Mac | the macOS shell is specified and not built (Q-F16-3); macOS keeps `fire` and the page in a browser |
| GNOME shows no status icons | D-F16-11's rule: the window is the app; said in the docs |
| The Linux agent does not answer a process of the user's service manager | the page says `ELEVATION_UNAVAILABLE` and the terminal command (D-F16-14); found on a test machine |
| Tauri's hooks for navigation or new windows differ between its minor versions | the decisions are in `shell-core::navigation`; `shell` adapts to the hook, and A-F16-7's manual run proves the result |
| A web view sends something other than `Sec-Fetch-Site: none` for the shell's navigation, and F12 refuses the page | seen at once on Windows with WebView2; for the two WebKit engines, on test machines; the answer would be an F12 change asked by number, never a looser check here |
| The shell and the service of different versions after a partial update | the shell reads only fields of `/fire/v1` that every version keeps (D-F12-24) and says when it is older than Fire (D-F16-16) |
