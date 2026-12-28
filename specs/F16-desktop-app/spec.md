# F16 — Desktop app

**Status:** M7. Built for Windows and Linux (§7.1, §7.2); the macOS app is specified and not built (D-F16-20).
The desktop app is a small Tauri program —
the **shell** — that puts the page Fire already serves (F12 D-F12-53: the setup view of F13 and the dashboard of
F14) in a window of its own, keeps an icon in the system tray, starts and stops the per-user service, hands the
window its session without a token ever being shown, and tells the person when Fire needs them while no window
is open. It holds no Fire logic: everything it knows comes from the `fire` program beside it and from the local
API, and everything it changes goes through them. Installing it, signing it and updating it are F17's; this
spec says what the shell needs from F17 and asks for it (§6). It builds on M5's page (F12 §9, F13 §9). Where this
spec names a command or a code of F17's, it uses F17's, and where F17 settles another shape, the shell follows F17
(§6).

**Owns:** `apps/desktop` — its own Cargo workspace, its own small web package for the shell's own pages, its
Tauri configuration and capabilities, its icons.
**Depends on:** F12 (the page, the session, the status and the stream), F13 and F14 (the page shown), F15 (the
`fire` commands the shell runs), F17 (the bundles, the per-user service, signing and updates).

## 1. Why

A person who installs an application expects four things a browser tab does not give: a window that is not
lost among tabs; something by the clock while no window is open, that says whether the thing is working and
starts and stops it; the model still available after a restart, without opening anything; and a word from the
application when it needs them — a plan to approve, a restart to make. The page already does everything else,
and it does it the same way in a browser on a machine with no desktop app. So the shell adds exactly those four
things and nothing that the page or the `fire` command already does.

It is also a second program on the person's account that starts other programs and opens a web view on a local
port. Every way into Fire that F12 closed (§3 there) must stay closed with the shell running: the shell must not
be the program through which a web page, a program squatting on Fire's port, or a link in a model's licence
reaches the control plane. That is why it holds no token of its own beyond one read-only session, exposes no
command to the page it shows, and lets the window go nowhere but Fire's own origin (§3).

## 2. Scope

**In (M7).**

| Part | What it does | Decision |
|---|---|---|
| The program | a Tauri 2 shell in its own workspace; one instance per account; links no Fire crate but `fire-types` and `fire-net`'s loopback client | D-F16-1, D-F16-2, D-F16-21 |
| Finding Fire | the `fire` program beside the shell, by absolute path | D-F16-3 |
| The per-user service | its states, read and changed through `fire service`; a child process where the account has no service manager | D-F16-4, D-F16-19 |
| The window | one window on the page Fire serves, opened with a launch address from `fire open`, kept on Fire's origin | D-F16-5, D-F16-7, D-F16-8 |
| The shell's own pages | the few states in which there is no page of Fire's to show: not set up, stopped, not answering, about | D-F16-9, D-F16-22 |
| Status and events | one read-only session of the shell's own, for the tray and the notifications | D-F16-6 |
| The tray | an icon in four forms, a tooltip and a fixed menu | D-F16-10, D-F16-11 |
| Notifications | a plan to review, a question, a restart, an administrator's prompt, setup done or failed, a model stopped, an update | D-F16-12 |
| Open at sign-in | the shell's own entry, separate from the service's | D-F16-15 |
| Updates | none of its own: F17's updater replaces the shell with Fire, and the shell starts itself again once | D-F16-16 |

**Not in M7, on purpose.**

| Not built | Why | Comes with |
|---|---|---|
| A second copy of any page, or any page of the shell's own beyond D-F16-22's | the page is Fire's, served by the server it describes; a copy would be a second view to keep in step | — |
| A command of the shell's exposed to Fire's page | a command the page can call is a command a script in the page can call (§3, W2); nothing the page does needs one | — |
| The shell's own updater | one manifest, one key, one anti-rollback rule for everything of a release (F17 D-F17-8) | — |
| Sign-in handled by the shell | the page's device grant (F12 D-F12-63) through F08's crate on the server; the shell only opens the link in the system browser (D-F16-13) | — |
| The administrator's prompt | the helper's, started by the server (F04, F12 D-F12-69); the shell only draws attention to it (D-F16-14) | the macOS dialog: F04 and F17 (`AR-F04-F16-1`) |
| A system-scope install | a machine-wide Fire is a managed node's (F19), run by a service account with no desktop; the shell on such a machine says so and opens nothing | M8 decides whether it ever shows one |
| Several state roots, several Fires | one account, one Fire (D-F01-11's user scope) | pairing, after v1 |
| A store listing (an operating system's application store) | direct download only in v1 (Q-F16-7) | — |

**Out, always.** Deciding anything Fire decides; reading or writing a file of the state root; holding the admin
token; any logic of setup, the dashboard, sign-in or elevation.

## 3. The threat model

In the form of F12 §3. Each line is a way the shell could become a way into Fire that
F12 closed, with its control, its decision and the test that fails if the control is removed (§7). They are
numbered W1 to W8 (W for the window), so that none reads as one of F04's privilege classes S1 to S4.

| # | The attack | The control | Decision |
|---|---|---|---|
| W1 | A program listens on Fire's port while Fire is stopped, and the window shows its page — which would then read the launch token in the address | the window is sent only to an address `fire open` returned, and `fire open` mints only for the server the state root records (F15, `AR-F15-F16-1`); F10's exclusive listener (D-F10-28), which `fire serve` binds with (F12 D-F12-46), keeps a second program off a port Fire holds; while Fire does not answer, the window shows the shell's own page and no address of Fire's | D-F16-5 |
| W2 | A script in the page calls the shell's commands | Fire's origin has no capability. Only the shell's own pages can call fixed, argument-free commands. Live controls also require a verified boot and an outstanding welcome. | D-F16-9 |
| W3 | A link, a redirect or a script takes the window to another site, which then looks like Fire | the window may show Fire's exact origin and the shell's own pages and nothing else; an `https` address is handed to the system's browser; every other navigation and every new window is refused | D-F16-8 |
| W4 | The launch token leaks through the shell: its log, its command line, a crash report, the web view's history or disk | the token reaches the shell only through a pipe from `fire`, and leaves it only as the address of one navigation; the shell writes no address anywhere; the web view keeps nothing on disk; the page removes the fragment before anything else (F13 D-F13-32) | D-F16-5, D-F16-18 |
| W5 | The shell's own session is used to change the machine | the shell's client has a `GET` and one `POST`, to `/fire/v1/sessions`; it has no code that writes, and a test reads its sources for any other route | D-F16-6 |
| W6 | A notification makes the person approve something they did not read | a notification is a fixed sentence that opens the window; approving is only ever done on the page, which shows the plan | D-F16-12 |
| W7 | The shell starts another program than Fire's (a `fire` earlier on `PATH`) | the `fire` beside the shell, by absolute path; never `PATH`, never a shell; arguments as an array | D-F16-3 |
| W8 | A tampered update replaces the shell | the shell is replaced only by F17's updater, from a release whose manifest signature it verified (D-F17-8) | D-F16-16 |

**What this does not defend against, said plainly.** A program running as the person can do anything the shell
can: run `fire open`, read `admin.token`, edit the sign-in entry, replace the shell's program in a per-user
folder. As in F12 §3, a program that runs as the person is the person as far as Fire can tell. The shell adds
no capability such a program did not already have, and that is the property it is held to.

## 4. Decisions

### The program

**D-F16-1 — A shell, not a second Fire.** The desktop app links no crate of Fire's that probes, plans, fetches,
starts a process of Fire's or writes the state root. It depends on exactly two: `fire-types`, for the ids and
the run's events (`fire_types::RunEvent`, F09 D-F09-38); and `fire-net` with its default features off, which is
the loopback client alone (`fire_net::loopback`, the standard library's socket, no TLS) — the one client every
part of Fire that talks to a program on this machine uses. `Status` and the stream's own events (`hello`,
`setup`, `operation`) are `fire-server`'s documents (`documents::status`, `events`), which the shell does not
link: it reads the few fields it uses into a view of its own (`shell-core::documents`) that keeps a word it does
not know as text, and a test holds that view to the server's checked-in OpenAPI document
(`crates/fire-server/openapi/fire-v1.json`, its `x-fire-events` included) — every field the view reads is there
with its type, and every state word the shell names is a word of the document's vocabulary — so the shell and
the server cannot disagree on a field without a test failing. Everything else it learns, it learns from the
`fire` program (D-F16-3) or from the local API; everything it changes, it changes through them. A test reads the
workspace's manifests and fails on any other `fire-*` dependency (A-F16-1). *Reason:* the architecture's line
for `apps/desktop` — "must not embed a second copy of the server logic" — taken literally; and every operation
the shell triggers is then one a person could type.

**D-F16-2 — Tauri 2, in a Cargo workspace of its own.** `apps/desktop/Cargo.toml` is a workspace with two
members, and the root workspace lists `apps/desktop` under `exclude`:

| Member | What | Tested |
|---|---|---|
| `shell-core` | everything the shell decides, as plain Rust with no Tauri and no operating system: the states of D-F16-4, the hand-off of D-F16-5, the navigation rule of D-F16-8, the tray's model of D-F16-10, the notifications of D-F16-12, the sign-in entries of D-F16-15, the relaunch rule of D-F16-16, the event-stream reader; each effect behind a trait with a recording fake. `#![forbid(unsafe_code)]` | everywhere, by `cargo test`, without a display |
| `shell` | the Tauri program: the window, the tray, the notifications, the runner of `fire`, the writer of the sign-in entry — each a thin implementation of a `shell-core` trait | built by the `desktop` job (D-F16-20); run by hand (D-F16-24) |

*Reasons.* Tauri brings several hundred crates and, on Linux, the WebKitGTK development libraries at link time.
Inside the root workspace every `cargo test --workspace` and clippy run would build it, the `rust` job of
F17 D-F17-3 would need those libraries, and every working copy's target folder would hold that large build as
well. A workspace of its own has its own `Cargo.lock`, its own target folder, its
own job, and its own `deny.toml` holding the root's rules (D-F16-21). The version of Tauri and of every plugin is
the newest 2.x release when the code lands, pinned in that lock.

**D-F16-3 — Fire is the `fire` program beside the shell.** The shell finds `fire` by an absolute path made from
its own program's path, and nowhere else: never `PATH`, never a setting, never an environment variable.

| | Windows | Linux | macOS |
|---|---|---|---|
| The shell | `<folder>\ever-fire-desktop.exe` | `<folder>/ever-fire-desktop` | `Ever Fire.app/Contents/MacOS/ever-fire-desktop` |
| `fire` | `<folder>\fire.exe` | `<folder>/fire` | `Ever Fire.app/Contents/MacOS/fire` |

F17 places them so (`AR-F17-F16-2`), with `fire-helper` where D-F17-13 says. At start the shell runs
`fire --version` and reads its line (D-F15-5); a missing file is `FIRE_NOT_FOUND` and a file that does not answer
is `FIRE_NOT_RUNNABLE` (the table of D-F16-4). Every run of `fire` is a program started with an argument array —
never through a shell — with no console window on Windows (the process-creation flag that suppresses one), its
standard output read as one JSON document (`--json`, D-F15-3), and its exit code read by number. The
environment is the shell's own, unchanged: `FIRE_STATE_DIR` and `FIRE_SCOPE` reach `fire` as the person set them.

**D-F16-4 — The shell's states, and what each shows.** The shell's state is worked out by one function of
`shell-core` from what `fire` says, and every state has one window content and one tray form:

| What `fire` says | State | The window shows | Tray form (D-F16-10) |
|---|---|---|---|
| no `fire` beside the shell, or it does not answer `--version` | `FIRE_NOT_FOUND`, `FIRE_NOT_RUNNABLE` | the shell's page: the app is incomplete, reinstall it | stopped |
| `fire service status --json` (`AR-F15-F16-2`) refuses with the reason `SERVICE_MANAGER_UNAVAILABLE` — the account has no service manager to register with (F17's code for it, with exit 48 `service_failed`) | `child` (D-F16-19) | as below, for the shell's own child | as below |
| `registered: false` | `SERVICE_NOT_REGISTERED` | the shell's page: Fire is not set up to run on this account; "Set up Fire" runs `fire service install`, which registers the service and starts it (F17 D-F17-35) | stopped |
| `registered: true`, `running: false` | `SERVICE_STOPPED` | the shell's page: Fire is stopped; "Start Fire" runs `fire service start` | stopped |
| `running: true`, and `fire open --no-browser --json` exits 40 | `SERVER_NOT_ANSWERING` | the shell's page: Fire is starting or not answering; it tries again after 1, 2, 5 and then every 10 seconds, and says so | working |
| `fire open` exits 5 `state_unsupported` or 6 `permission_denied` | `STATE_NEWER`, `PERMISSION_DENIED` | the shell's page with the command's own sentence and code | attention |
| `fire open` prints an address | `connected` | Fire's page (D-F16-5) | from `Status` (D-F16-10) |

A state's page says what the person can do, in the catalogue's words, and the `fire` command it stands for, so
that a person at a terminal can do the same. The shell asks `fire service status` when it starts, when a
person presses a button of these pages or of the tray, and when its own event stream ends (D-F16-6) — never on
a timer while connected. A start — `fire service install`, `fire service start`, or the child of D-F16-19 —
that fails with 3 `state_not_initialised` (or whose service reports that reason, F17 D-F17-34) is answered by
`fire state init` and one more start, because the person installed an application whose first need is that root
(the reasoning of F12 D-F12-55); any other failure is drawn with its sentence and code.

### The window and the page

**D-F16-5 — The window is handed its session in a launch address that only `fire` makes.** To show Fire's page
the shell runs `fire open --no-browser --json` (`AR-F15-F16-1`), which mints a launch token with the admin token
for the server the state root records and prints `{ "address", "base_url", "server_id", "expires_in_s" }`
instead of starting the system's opener. The shell sends the window to `address` — the page then reads the
fragment, removes it and opens its own session (F12 D-F12-54, F13 D-F13-32) — and keeps nothing of it.

- The shell never reads `admin.token`, never presents the launch token anywhere, and never writes the address:
  not in its log, not in a notification, not in an error. The token reaches it through a pipe and leaves it as
  one navigation.
- The navigation is made by the shell's own code, never by a page: a request the web view starts by itself
  carries `Sec-Fetch-Site: none`, which F12 accepts for the page (D-F12-53), where a navigation started by the
  shell's own page would be another site's and be refused.
- *When the page's session is dead.* A session ends with the server that made it, or after twelve hours
  (D-F12-15). The shell knows which server it opened the window on (`server_id`, `AR-F12-F16-2`) and when. When
  the person opens the window — from the tray, a notification, or by starting the app again — and the server
  is another or eleven hours have passed, the shell sends the window to a new launch address first. It never
  does so while the window is shown: a person in the middle of a review keeps their page.

**D-F16-6 — The shell's own session reads, and only reads.** For the tray and the notifications the shell needs
`Status` and the stream while no window is open. It opens a session of its own the same way — a second
`fire open --no-browser --json`, whose token it presents at `POST /fire/v1/sessions` through
`fire_net::loopback` — holds the session token in memory only, reads `GET /fire/v1/status` when the stream says
`hello` and holds `GET /fire/v1/events` (D-F12-18), drawing from `status` events where the server sends them
(`AR-F12-F14-3`) and reading `status` again on `setup` and `operation` events where it does not. A `401` ends the
session; the shell opens another once and, if that is refused too, asks `fire service status` (D-F16-4). The
stream's framing is read by a reader of `shell-core` with A-F13-7's tests (every chunk boundary, `hello` first,
a comment is not an event). The client has no route but those three, by test (W5).

**D-F16-7 — One window.** One main window, titled "Ever Fire", created hidden when the shell starts and shown
on demand; it opens at 1470 × 860 logical pixels or nine tenths of the screen's work area, whichever is smaller,
and cannot be made smaller than 360 × 480 (the page reads at 320, D-F13-14). Closing it hides it while the
shell has a tray (D-F16-11) and quits the shell when it has none; hiding keeps the page, its session and its
stream as they are. Starting the app again while it runs shows the window of the running one (one instance per
account; `--background` shows nothing). The shell remembers nothing between two runs — not the window's size,
not its place (D-F16-18).

**D-F16-8 — The window goes to Fire's origin and nowhere else.** A pure function of `shell-core` decides every
navigation and every request for a new window, from the address alone:

| Address | Done |
|---|---|
| exactly `http://127.0.0.1:<port>` of the connected server, any path | shown in the window |
| the shell's own pages (the scheme Tauri serves them on) | shown in the window |
| `https:` anything, from a link the person followed | handed to the system's browser through its opener (as F12 D-F12-54 starts it: a program and an argument array), never shown in the window |
| anything else — `http:` of another host or port, `file:`, `data:`, `javascript:`, a custom scheme | refused, and counted in the log by its scheme alone |
| any request for a new window | treated as a link: `https:` to the system's browser, anything else refused |

Downloads are refused. The web view's developer tools are off in a release build. The web view is incognito —
nothing of the page is kept on disk by the web view (its cache, its storage, its cookies) where the platform
offers that mode; where a platform's web view still needs a folder of its own, it is under the shell's per-user
folder and holds no page data (D-F16-18). A licence's or a sign-in's address on the page is a link
(F13 D-F13-37) and opens in the system's browser by this rule, which is how sign-in works from the window
(D-F16-13).

**D-F16-9 — Only bundled pages get shell commands.** The Tauri
capabilities of the program grant nothing to Fire's origin: no capability names it among its remote addresses,
the global Tauri object is not injected, and a command called from Fire's page is refused by Tauri's own check.
The shell's own pages (D-F16-22) may call exactly these, each taking no argument:

| Command | Does |
|---|---|
| `set_up_fire` | `fire service install`, which registers the service and starts it (D-F16-4) |
| `start_fire` | `fire service start`, or the child of D-F16-19 |
| `try_again` | asks `fire service status` and moves to the state it says |
| `open_in_browser` | `fire open`, which opens the page in the system's browser — the way out when the window cannot show it |
| `about` | returns the shell's version and `fire --version`'s line |
| `initial_state` | returns the current bundled page after its listener attaches, or nothing while the server owns the window. No address or launch token is returned. |

Four additional commands serve the F21 first-boot page. They are refused outside a verified
Live session awaiting a user choice. `live_status` reads local measurements, `live_connect`
opens the network picker, `live_offline` requires verified NetworkManager shutdown and
`live_continue` leaves the network alone. Both start actions keep the existing setup review.
None accepts a path, argument, credential or address. A-F16-6 checks the capability files.

### Tray, notifications, sign-in and elevation

**D-F16-10 — The tray: four forms, words, and a fixed menu.** The icon has four forms, each a different shape as
well as a different colour (D-F13-14: nothing said by colour alone), and the tooltip says the state in words:

| Form | When | Tooltip (catalogue) |
|---|---|---|
| ready | `Status.state` `ready` and no alert | "Ever Fire is serving models" |
| working | `setting_up`, `tuning`, `updating`; `SERVER_NOT_ANSWERING` | "Ever Fire is working" / "… is starting" |
| attention | `new`, `degraded`, `error`; `status.setup.waiting` present; any alert (`AR-F12-F14-2`); `STATE_NEWER`, `PERMISSION_DENIED` | the state's sentence, or "Ever Fire needs you" |
| stopped | the service is not running or not registered; `FIRE_NOT_FOUND` | "Ever Fire is stopped" |

The menu, in this order: the state as a line that cannot be pressed; **Open Ever Fire**; a separator; **Start
Fire** or **Stop Fire** (one of them, by state); **Open at sign-in** with a check mark (D-F16-15); a separator;
**About Ever Fire**; **Quit**. Pressing the icon itself opens the window on Windows and Linux; on macOS it opens
the menu, as a menu-bar item does there. A state word the shell's view of `Status` (D-F16-1) does not know is shown as
"Ever Fire says: `<word>`", never dropped. On macOS the app shows in the Dock while its window is open and only
in the menu bar while it is not.

**D-F16-11 — Where there is no tray.** The tray is used where the platform can show one: on Windows and macOS
always; on Linux when the status-notifier library loads and a status-notifier host answers on the session bus
(the `org.kde.StatusNotifierWatcher` name), read once at start through a trait. Without a tray the shell has no
hidden state: closing the window quits the shell — the service keeps serving — and the docs page says that a
desktop without status icons shows Ever Fire as a window only.

**D-F16-12 — Notifications: when Fire needs the person, once, in fixed words.** From its own session (D-F16-6)
the shell notifies on these transitions, and on nothing else:

| Transition (the server's words) | Sentence (catalogue) |
|---|---|
| `status.setup.waiting` becomes `approval` | "Ever Fire has a plan ready for you to review." |
| `waiting` becomes `question` or `brain` | "Ever Fire has a question about the setup." |
| `waiting` becomes `reboot` | "Restart this computer to finish setting up Ever Fire." |
| a run's `elevation_requested` with `prompt: system` (F12 D-F12-64) | "Ever Fire is asking for an administrator's approval. Look for the system's prompt." |
| a setup run ends `DONE` | "Ever Fire is set up." |
| a setup run ends `FAILED` | "Ever Fire could not finish the setup." |
| an alert `MODEL_DEGRADED` or `MODEL_NOT_SERVED` is raised | "A model stopped answering." |
| an alert `FIRE_UPDATE_AVAILABLE` is raised | "A new version of Ever Fire is available." |

- *Once.* A transition notifies once per run, or once per alert's `since`, or once per version for an update;
  the shell keeps which in memory, so a restart of the shell can notify once more and never more than that.
- *Only when it helps.* Not while the window is shown and focused: the page is already saying it.
- *Fixed words.* A notification carries no text from a document — no model's name, no reason — because it can
  be read on a locked screen, and because a fixed sentence cannot be made to ask for anything (W6).
  Pressing it shows the window (D-F16-5's renewal applies).
- *The person's switch* is the operating system's own per-application setting for notifications; the shell
  has none of its own, and asks for permission where the system asks the application to (macOS).

**D-F16-13 — Signing in is the page's; the shell opens a link.** Ever sign-in from the window is the page's
device grant (F12 D-F12-63, `POST /fire/v1/auth/device`), carried by F08's crate inside the server: the page
shows the code and the verification address as a link, and the person's press opens it in the system's
browser by D-F16-8. The shell has no sign-in code and holds no Ever token. This answers F08's Q-F08-11:
nothing about the flows is in the shell. Should F08 make the loopback flow the default
(Q-F08-3), the server opens the browser itself (F12 D-F12-54's opener); the shell still does nothing.

**D-F16-14 — The administrator's prompt is the system's, started by the server; the shell points at it.** An
elevated action is started by the server's `Host` as `fire setup` starts it (F12 D-F12-69, F04 D-F04-73). From
the desktop app the server runs as the per-user service, which has no terminal, so:

| | Windows | Linux | macOS |
|---|---|---|---|
| Who asks | the system's prompt, on the desktop of the person's session | `pkexec`, through the session's authentication agent where it answers a process of the person's service manager | nobody until the graphical prompt exists (`AR-F04-F16-1`); `sudo` needs a terminal the service does not have |
| What the person sees | the system's prompt; the shell's notification of D-F16-12 | the agent's dialog; the notification | the page's refusal `ELEVATION_UNAVAILABLE` (17) and the command that carries the run on from a terminal (`fire setup --resume`) |

The shell never shows a prompt of its own, never asks for or carries a password, and never starts the helper.
Whether the Linux agent answers a process the person's service manager started is not yet proven on real
hardware; where it does not, the page says `ELEVATION_UNAVAILABLE` as on macOS.

**D-F16-15 — Two sign-in entries, two owners.** The service starting at sign-in — so that models answer without
anything open — is the service's registration (F17), shown and changed on the dashboard's Settings (F14
D-F14-18). The shell starting at sign-in — so that the tray icon is there — is the shell's own entry, shown and
changed by **Open at sign-in** in the tray menu. Each switch means one thing and has one owner. The shell's
entry starts it with `--background` (no window) and is, per system:

| | Entry |
|---|---|
| Windows | the value `EverFireApp` under the person's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, holding `"<folder>\ever-fire-desktop.exe" --background` |
| Linux | `$XDG_CONFIG_HOME/autostart/co.ever.fire.app.desktop` (default `~/.config`), with `Exec=` the shell's absolute path and `--background`, no field expanded by a shell |
| macOS | `~/Library/LaunchAgents/co.ever.fire.app.plist`, label `co.ever.fire.app`, its program and arguments an array, `RunAtLoad`, limited to the graphical session |

The entry's presence is the setting: the shell keeps no file saying whether it is on. Turning it on writes the
entry from the shell's own path; turning it off removes it; at each start, when it is on, it is written again,
so a moved application still starts. The names follow F04's hook entries (`co.ever.fire.resume.*`, D-F04-84)
with `.app`, and the service's entries are F17's under other names (`AR-F17-F16-3`). The desktop installer turns
it on at install (`ever-fire-desktop --open-at-sign-in on`, `AR-F17-F16-4`); a bundle that has no installer
leaves it off until the person turns it on. The formats are written by `shell-core` as text, tested against
fixtures; the shell writes them itself rather than through a plugin, so that the exact entry is ours to test
and to remove.

### Updates, quitting, files

**D-F16-16 — Updates are F17's; the shell starts itself again once.** The shell has no updater. Each release
lists the shell of every target it builds as an artifact of kind `desktop` (D-F17-8 named it), signed with the
rest, and F17's updater replaces the shell with `fire` and `fire-helper` in one swap (`AR-F17-F16-1`). The page
offers the update (F14 D-F14-18) and the shell notifies of it (D-F16-12). After an update the service runs the
new `fire`; when the shell sees `Status.version` differ from its own, it runs its own program file with
`--version` and, when that file now says the server's version, starts it with `--relaunched-for <version>` and
ends; the new shell does not start itself again for the same version. When the file still says the old
version — a bundle F17 does not replace — the shell carries on and its about page says that the window is from
an older version than Fire. *Reason:* one manifest and one key for everything of a release; a second updater
would be a second thing to verify, to sign and to roll back.

**D-F16-17 — Quit leaves Fire running; Stop stops it.** **Quit** ends the shell — the window, the tray, its
session — and nothing else: the service keeps serving the models programs use, and the menu's line says so.
**Stop Fire** runs `fire service stop` after a confirmation that says programs using models on this computer
get no answer until Fire is started again; **Start Fire** runs `fire service start`. In the child mode of
D-F16-19, Quit stops the child too, and its menu line says "Quit (stops Fire)".

**D-F16-18 — What the shell writes, and where.** Three things, and nothing in the state root:

- its sign-in entry (D-F16-15), when the person turns it on;
- its log — `%LOCALAPPDATA%\Ever Fire\logs\desktop.log` on Windows, `$XDG_STATE_HOME/ever-fire/desktop.log`
  (default `~/.local/state`) on Linux, `~/Library/Logs/Ever Fire/desktop.log` on macOS — at most two files of
  one mebibyte. A line holds a moment, the shell's state word, the `fire` sub-command it ran by its fixed words
  (`service start`, `open`), its exit code, and a navigation refused by its scheme. Never an address, a token, a
  path but the shell's own, or a word of a document;
- the folder a platform's web view needs for itself, under the shell's per-user folder, holding no page data
  (D-F16-8).

Uninstall removes all three (`AR-F17-F16-4`).

**D-F16-19 — Where the account has no service manager, the shell runs Fire itself.** When `fire service status`
refuses with `SERVICE_MANAGER_UNAVAILABLE` (a Linux account without a user service manager, say; D-F16-4's
table), the shell starts `fire serve --json` as its own
child — an argument array, no console — reads its first line (D-F12-25) for the address, and from then on
behaves as with a service, through `fire open`. The tray's menu says that Fire runs while this app runs and that
it will not start at sign-in. **Stop Fire** and **Quit** end the child in order with `fire stop`
(`AR-F15-F16-3`), which asks the server to end through the local API (`AR-F12-F16-1`) — on every system the
same way, without a signal. A child that ends by itself is not started again by the shell: the state becomes
`SERVICE_STOPPED` and the person decides. A port another program holds is `listen_failed` (46) and drawn with
its sentence and the port.

### Build, dependencies, the shell's pages, tests

**D-F16-20 — Built by the pipeline for Windows and Linux; on a Mac for macOS.** A job `desktop` of the pipeline
(F17's file, `AR-F17-F16-5`) builds the shell for four targets within the rules of F17 D-F17-3 and D-F17-4:

| Target | How | Within D-F17-4 because |
|---|---|---|
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | cross-built in a container holding the GTK 3, WebKitGTK 4.1 and libsoup 3 development packages of the glibc floor's distribution (D-F17-2), the ARM64 ones from its multi-architecture archive | these are the system's libraries, linked as every Linux program links them; no vendor kit |
| `x86_64-pc-windows-gnullvm`, `aarch64-pc-windows-gnullvm` | cross-built with the LLVM MinGW toolchain already pinned; the icon and manifest by its resource compiler; the installer by F17 | to be **proven by the first green build, not argued** — F17 D-F17-4's own test of its rule: whether every crate of the Windows web view's path links without Microsoft's kit. If one does not, that crate is changed or the Windows shell is built on a Windows machine, and this row says which |
| `aarch64-apple-darwin`, `x86_64-apple-darwin` | **on a Mac only** | the shell links the system's application and web-view frameworks, which only Apple's kit provides; D-F17-4 says such a program is "built on a machine of that platform" |

The `fire` binaries are not rebuilt by the job: the bundle takes the six the `targets` job made (F17). Until a
Mac can build and sign (Q-F16-3), the macOS desktop app is specified and not built, and a person on macOS uses
`fire` and the page in a browser (`fire open`), which M5 already serves.

**D-F16-21 — Dependencies, licences and the system's libraries.** Recorded as AGENTS.md rule 9 asks:

| Dependency | Licence | Why |
|---|---|---|
| `tauri`, `tauri-build` | MIT or Apache-2.0 | the stack AGENTS.md rule 7 names |
| `tauri-plugin-single-instance` | MIT or Apache-2.0 | one instance per account (D-F16-7) |
| `tauri-plugin-notification` | MIT or Apache-2.0 | D-F16-12 |
| `fire-types`, `fire-net` (no default features) | Apache-2.0 | D-F16-1 |
| `windows` at the version the root workspace pins (0.62), for its registry functions: the sign-in entry on Windows, called from `shell` only (`shell-core` forbids unsafe code) | MIT or Apache-2.0 | D-F16-15 |
| the shell's pages: `solid-js` at run time; `vite`, `vite-plugin-solid`, `typescript`, `vitest`, `happy-dom` to build and test | MIT, Apache-2.0 | the same toolchain as `apps/web` (F13 D-F13-2) |

Considered and left out: the plugins for opening links, for starting programs, for sign-in entries and for
updates — each does less than the shell must test or more than it may do (D-F16-3, D-F16-15, D-F16-16); the
isolation pattern for the shell's own pages — they hold no code but ours and take no data from a page of
Fire's. **The system's libraries the shell uses at run time, never shipped by it:** the WebView2 runtime on
Windows (Microsoft's, installed with the system or by the person; Q-F16-5), WebKitGTK 4.1, GTK 3 and the
status-notifier library on Linux (LGPL, the distribution's; Q-F16-4), and the system's frameworks on macOS.
One file that is not ours is shipped, on Windows: the runtime's loader, a library of Microsoft's (§7.2, Q-F16-10).
`apps/desktop/deny.toml` holds the root's rules; the third-party inventory covers this workspace
(`AR-F20-F16-1`).

**D-F16-22 — The shell's own pages.** Four pages cover states without a Fire page (D-F16-4).
About and the F21 welcome are also bundled in `apps/desktop/ui/` with SolidJS and Vite.

| Page | Says | Buttons (D-F16-9) |
|---|---|---|
| Not set up | Fire is not set up to run on this account; what setting it up does | `set_up_fire`, `open_in_browser` |
| Stopped | Fire is stopped, models do not answer | `start_fire` |
| First Live session | USB capacity, network, cache, data lifetime and consent | `live_status`, `live_connect`, `live_offline`, `live_continue` |
| Not answering | Fire is starting or not answering; when it tries again | `try_again`, `open_in_browser` |
| Problem | the state's sentence and, where `fire` gave one, its own sentence and exit code | `try_again` |
| About | the shell's version and `fire`'s line, the licence (Apache-2.0), that there is no warranty (F13 D-F13-105), the sentence of the trademarks | — |

Each takes the state it shows from the shell's code, never from an address. The pages follow F13's rules: no
remote resource, a content-security policy allowing their own origin and what Tauri's own messaging needs and
nothing else, words in a catalogue (`ui/src/i18n/en-GB.ts`), WCAG 2.2 level AA (F13 D-F13-49).

On every bundled document load, install the listener before asking for the current state.
Treat the local protocol root and its index document identically. A later push supersedes a
pending initial reply. A connected Fire window receives no replacement shell page. The
bootstrap command has no arguments and the existing local-only origin restriction applies.

**D-F16-23 — Words.** Every sentence the shell shows — its pages, the tray, the notifications, its errors — is a
message of its catalogues (`shell-core/src/words.rs` for the tray and the notifications, the pages' for the
pages), in plain British English, ready for other languages as F13 D-F13-50 is. In text the product is
"Ever Fire™" on first mention; the name the operating system shows for the application is
"Ever Fire" (Q-F16-2).

**D-F16-24 — Tests: the core everywhere, the program by hand, nothing machine-wide here.** `shell-core`'s tests
run on any machine with recording fakes: the runner of `fire` (each command, its output, its exit code), the
loopback server (F03's test server), the clock, the tray, the notifier, the sign-in entry's writer, the
platform's answers (a tray host, a web view). The pages' tests run in Vitest as `apps/web`'s do. By hand, the
program is run (on Windows x64) only in **development mode** — `--dev-root <dir> --fire <path>`: Fire is the
`fire` named, run as the shell's child on that state root (D-F16-19); `fire service` is never called; no sign-in
entry is written; the log goes to standard error — so that nothing machine-wide changes on the machine it runs on.
A release build accepts these flags too, and with them changes nothing outside the folder named.

## 5. Per operating system

| | Windows (x64, ARM64) | Linux (x64, ARM64) | macOS (ARM64, x64) |
|---|---|---|---|
| Web view | WebView2 (Chromium-based), the system's runtime | WebKitGTK 4.1 | the system's WebKit |
| Minimum system | D-F17-2: Windows 10 22H2, 11 | glibc 2.35 with WebKitGTK 4.1 | macOS 14 |
| Tray | the notification area | a status-notifier host where one answers (D-F16-11) | the menu bar |
| Notifications | the system's notifications, under the application's identity (`co.ever.fire`), which the installer registers | the desktop's notification service on the session bus | the system's notifications, after the person allows them |
| Open at sign-in | the person's `Run` value (D-F16-15) | an XDG autostart entry | a launch agent |
| The service | F17's per-user registration, without a console window (`AR-F17-F16-3`) | F17's user unit; the child where there is no user service manager | F17's launch agent |
| The administrator's prompt | the system's, from the service (D-F16-14) | the session's agent, where it answers | none until `AR-F04-F16-1` |
| Built | by the pipeline (§7.2) | by the pipeline (§7.2) | on a Mac (Q-F16-3) |
| Run by hand | in development mode, and installed by its installer (x64) | no | no |

**Not on a platform, on purpose:** a system-scope install on any of them (§2). **Unproven until a test machine
of that family runs it (Q-F16-3 for macOS):** everything at run time on Linux and macOS, and on Windows ARM64; the
tray on GNOME and KDE; notifications on every system but Windows; the sign-in entries started by a real sign-in;
WebView2 absent; the Linux agent answering the service; the relaunch after a real update. The cross-builds and
`shell-core`'s tests prove what they can; the rest is listed here by name until it has run.

## 6. What the desktop app asks of other specs

Requests are numbered `AR-<receiving spec>-F16-n`, so that requests from different specs cannot collide. Each is
for the receiving spec to take up in its own decisions and code. The shapes are proposals: where the receiving spec
writes another, the shell reads that one, and `shell-core`'s fakes follow it.

- `AR-F12-F16-1` **`POST /fire/v1/shutdown`**, admin token only (not a session, so a page cannot stop the
  server under its own feet), no body: the orderly end of D-F12-50, answered `202` before it begins. It is how
  `fire stop` and `fire service stop` end a server on every system, including a Windows process with no
  console to send an interrupt to.
- `AR-F12-F16-2` **`Status.server_id`**: an id made when the server starts (`srv_<ULID>`), so that a client can
  tell the server it opened a session on from a new one without comparing process ids.
- `AR-F15-F16-1` **`fire open --no-browser --json`** (with F12 §9's `AR-F15-6`): mint a launch token for the
  server the state root records and print `{ "address", "base_url", "server_id", "expires_in_s" }` without
  starting the opener; exit 40 when no server answers. It mints only after confirming that the server answering
  on the recorded port is the one the state root records — the shell relies on this check (W1) and makes none of
  its own.
- `AR-F15-F16-2` **`fire service install|uninstall|start|stop|status --json`** as F17 names them (D-F17-35), with what the shell relies on: `status` gives at least `registered` and `running`;
  `--json` on every sub-command; every sub-command refuses with the one reason `SERVICE_MANAGER_UNAVAILABLE`
  where the account has no service manager, before it changes anything; `install` registers the service to start
  at sign-in and starts it, as the installer does; `install` and `start` wait until the server answers or its
  first line says it cannot, and exit with that line's code.
- `AR-F15-F16-3` **`fire stop`**: ask the server that holds the state root to end in order (`AR-F12-F16-1`),
  wait for it to end; exit 40 when none answers.
- `AR-F17-F16-1` **The shell is an artifact of the release**: `kind: desktop` per target the `desktop` job
  builds, in `release.json` with its digest, signed with the rest; F17's updater replaces it with `fire` and
  `fire-helper` in one swap, and no other updater exists.
- `AR-F17-F16-2` **The layout of D-F16-3**: the shell and `fire` in one folder (Windows: D-F17-13's per-user
  folder; macOS: `Contents/MacOS/` of the application; Linux: the package's program folder), and the
  service registered with that `fire` — or, for a bundle that runs from a temporary mount, with the copy F17
  installs at a stable place, which the shell then also uses.
- `AR-F17-F16-3` **The per-user service as the shell drives it**: started at sign-in with no console window on
  Windows; ended through `fire stop`; registered under names other than the shell's `.app` entries; reported by
  `fire service status` (`AR-F15-F16-2`).
- `AR-F17-F16-4` **The installer and the uninstaller**: install turns the shell's sign-in entry on by running
  `ever-fire-desktop --open-at-sign-in on`, and registers the application's identity for notifications on
  Windows (a Start menu entry with `co.ever.fire`); uninstall runs `--open-at-sign-in off` and removes the
  shell's log folder and web-view folder (D-F16-18).
- `AR-F17-F16-5` **The `desktop` job and signing**: the job of D-F16-20 in `.github/workflows/ci.yml`; the shell
  signed as `fire` is (Authenticode on Windows; Developer ID and notarisation on the Mac that builds it), so
  that the system names its publisher, shows its notifications and keeps its sign-in entry.
- `AR-F04-F16-1` **The graphical administrator's prompt on macOS** for a helper started by a process with no
  terminal (F04's Q-F04-14, placed in M7 there), so that an elevated step works from the desktop app on macOS.
- `AR-F13-F16-1` **The page in a window**: the no-session state also names the desktop app ("open it again from
  the Ever Fire app, or run `fire open`"); every link to another host opens a new browsing context
  (`target="_blank"`, `rel="noopener noreferrer"`), which the shell turns into the system's browser (D-F16-8).
- `AR-F20-F16-1` **Docs and inventory**: `docs/desktop.md` (what the app does, the two sign-in switches, what it
  writes, Linux without status icons, macOS without the prompt), and `apps/desktop`'s dependencies in the
  third-party licence inventory.

**Asked of F16 by F17.** `AR-F16-40` and `AR-F16-41` there. Met here: the
service started and stopped only through `fire service` (D-F16-4, D-F16-17), no updater of the shell's own and a
start of itself once after an update (D-F16-16), a program per target the `desktop` job builds (D-F16-20). Taken
up here, each as a decision of its own: `fire install --method desktop` at the
first start of a `.app` or an AppImage that has no install record (beside D-F16-4's `SERVICE_NOT_REGISTERED`,
which `fire install` then answers); notifications for `update.rolled_back` and `ROLLBACK_FAILED` in D-F16-12's
fixed form; the helper's placing command on the shell's Problem page where a bundle cannot carry the helper
(F17 D-F17-33); and the AppImage, whose contents wait on Q-F16-4.

## 7. Acceptance criteria

Every criterion is a test of `shell-core` or of the pages, a check of the configuration, or a run by hand.
*(needs a test machine)* marks what has not yet run on real hardware.

- **A-F16-1** (D-F16-1, D-F16-2) `apps/desktop`'s manifests name no `fire-*` crate but `fire-types` and
  `fire-net` with `default-features = false`; the root workspace excludes `apps/desktop`; `shell-core` forbids
  unsafe code; its tests pass with no display; every field the shell's view of `Status` and of the stream's own
  events reads is in `crates/fire-server/openapi/fire-v1.json` with the same type, and every state word the
  shell names is in that document's vocabulary.
- **A-F16-2** (D-F16-3, W7) Over a recording runner: `fire` is always started by the absolute path beside the
  shell, with an argument array, no console window on Windows, and the environment unchanged; with no file the
  state is `FIRE_NOT_FOUND`, and with a file that does not answer `--version`, `FIRE_NOT_RUNNABLE`.
- **A-F16-3** (D-F16-4) Every row of D-F16-4's table, driven by recorded `fire` outputs and exit codes, gives
  its state, its window content and its tray form; `service start` failing with 3 is followed by `state init`
  and one more start; nothing asks `fire service status` on a timer while connected.
- **A-F16-4** (D-F16-5, W1, W4) The window is sent only to the `address` a recorded `fire open` printed; the
  shell's log, its errors and its notifications, written through a run that minted ten addresses, hold no
  address, no token and no fragment; a window opened on another `server_id`, or after eleven hours, is sent to
  a new address when it is next shown and never while it is shown.
- **A-F16-5** (D-F16-6, W5) Against F03's loopback test server: the shell opens one session, reads `status` at
  `hello`, follows `status`, `setup` and `operation` events; a `401` opens one more session and then asks
  `fire service status`; the stream reader passes A-F13-7's cases; a test over the sources finds no route but
  `/fire/v1/sessions`, `/fire/v1/status` and `/fire/v1/events`, and no method but `GET` and that one `POST`.
- **A-F16-6** (D-F16-9, W2) The capability files grant Fire's origin nothing and the shell's pages exactly the
  six ordinary and four gated Live commands. `withGlobalTauri` is off. Each command takes no argument. Run by hand on Windows x64. A command
  called from Fire's page in the window is refused.
- **A-F16-7** (D-F16-8, W3) The navigation function, over a table of addresses: Fire's exact origin and the
  shell's pages are shown; `https:` goes to the opener; every other scheme, host and port is refused; a new
  window is a link. Run by hand on Windows x64: a licence link on the page opens in the system's browser and the
  window stays on Fire.
- **A-F16-8** (D-F16-10, D-F16-11) The tray model gives, for every recorded status and every state of D-F16-4,
  its form, its tooltip and its menu in the fixed order; an unknown state word is shown, not dropped; without a
  tray host closing the window quits the shell.
- **A-F16-9** (D-F16-12, W6) Over a recorded stream of a whole setup (F13's `setup-elevated`): each transition of
  the table notifies once, with its fixed sentence; none while the window is focused; a replay of the same
  stream notifies nothing more; no notification holds text from a document.
- **A-F16-10** (D-F16-15) The three entries are written exactly as their fixtures, from the shell's path; off
  removes them; on at a new path rewrites them; development mode writes none.
- **A-F16-11** (D-F16-16) With `Status.version` newer and the program file answering the new version, the shell
  starts it once with `--relaunched-for`; the started shell does not do so again; with the file still old, it
  carries on and says so.
- **A-F16-12** (D-F16-17, D-F16-19) Quit ends the shell and runs nothing; Stop is confirmed and runs `fire service
  stop`; with `fire service` refusing with `SERVICE_MANAGER_UNAVAILABLE`, the shell starts `fire serve --json`
  as its child (and a child that exits 3 is followed by `fire state init` and one more start), and Quit and Stop run
  `fire stop`; a child that ends by itself is not started again.
- **A-F16-13** (D-F16-18) Over a run through every state, the files written are the log and nothing else (no
  sign-in entry in development mode); no log line holds a path but the shell's own.
- **A-F16-14** (D-F16-20) The `desktop` job builds the shell for Linux x64 and ARM64 and Windows x64 and ARM64,
  prints each file's type and digest, holds the glibc floor on Linux, and imports nothing on Windows that is
  neither the system's nor the web view's own loader; or the row of D-F16-20 says what changed and why. macOS:
  not built *(needs a Mac, Q-F16-3)*.
- **A-F16-15** (D-F16-22, D-F16-23) The shell's pages render each state from `shell-core`'s words with no remote
  resource and the content-security policy of D-F16-22; the structural accessibility tests of A-F13-29 pass on
  them; no sentence of the shell is outside its catalogues.
- **A-F16-16** (the exit demo) In development mode on Windows x64, with the real `fire serve` as the
  shell's child on a scratch root: the window opens on Fire's page with a session and no token visible
  anywhere; setup and every dashboard page work in it (F14 A-F14-17); closing hides to the tray; the tray's
  forms follow a run made in another terminal; a notification appears while the window is hidden; Stop and
  Start work; Quit ends the child. The same on Linux and macOS, the service at a real sign-in, a real update and
  its relaunch *(needs a test machine)*.

### 7.1 The implementation

`apps/desktop` holds the workspace of D-F16-2 (excluded from the root's), `shell-core` with every decision of §4
and its tests, `shell` (the program, `ever-fire-desktop`) and `ui` (the shell's pages). Tauri 2.12, its single
instance, notification and dialog plugins, pinned in `apps/desktop/Cargo.lock`. Decisions of the implementation:

**D-F16-25 — The Windows sign-in entry is written through `windows-registry`.** The operating system's own
registry crate of the same bindings family as `windows` (MIT or Apache-2.0) gives a safe interface, so `shell`
has no unsafe code of ours at all; it replaces the `windows` row of D-F16-21.

**D-F16-26 — Stop's confirmation is the system's message dialog.** `tauri-plugin-dialog` (MIT or Apache-2.0)
shows the catalogue's sentence with **Stop Fire** and **Cancel**: a dialog of the operating system, not a page, so
no command is added to the shell's pages (D-F16-9 stays five). It joins D-F16-21's table.

**D-F16-27 — The shell's pages are handed their state by the program.** When one of its own pages has loaded,
the program calls the page's own function (`window.__everFireShell.show(state)`) with the state as data: the
page's sentences are its catalogue's, `fire`'s sentence and codes are drawn as they came. No address carries the
state, no event permission is granted, and no command is added.

**D-F16-28 — A child `fire stop` cannot end is ended as the system ends a program.**
`fire stop` (`AR-F15-F16-3`) asks the server through `POST /fire/v1/shutdown` (F12 D-F12-131). Where `fire stop`
fails while the child still runs — an older `fire` without the command — the shell kills it and waits for it, and
logs both.

**D-F16-29 — A Linux desktop's tray host is judged by the desktop's name until the bus check is written.** The
session-bus check of D-F16-11 needs a D-Bus client the shell does not link yet; until then a desktop whose
`XDG_CURRENT_DESKTOP` names GNOME (which shows no status icons by default) is taken to have no tray. Not yet
proven on real hardware, like everything at run time on Linux.

**D-F16-30 — Development mode's web-view folder is beside the named root.** `<dev-root>-desktop`: nothing is
written in the state root (D-F16-18), and nothing outside the place the person named.

**D-F16-31 — A notification does not open the window when pressed, yet.** The notification plugin offers no
press callback on the desktop; the window is opened from the tray. The fixed sentences of D-F16-12 are
unchanged. Revisited with the plugin.

**D-F16-32 — The alerts of D-F16-10 and D-F16-12 wait for `Status.alerts`.** The shell's view reads only fields
the server's OpenAPI document has (A-F16-1); `alerts` arrives with F14's `AR-F12-F14-2`, and then the tray's
attention form for an alert and the `MODEL_*` and `FIRE_UPDATE_AVAILABLE` notifications are added to the view and
its test.

What runs where: `shell-core`'s tests and the pages' tests run anywhere; the program is built for the four targets
of §7.2 and run by hand in development mode only, on Windows x64 (D-F16-24). The runs on Linux, macOS and Windows
ARM64, the service through `fire service` and signing (the code-signing certificates) wait, as §5 lists.

### 7.2 As built: the four targets

*Numbers.* D-F16-33, D-F16-34, A-F16-17.

D-F16-20's build is steps of the pipeline's `targets` job and not of the `desktop` job: the runner keeps no file
between jobs, and the bundles of F17 D-F17-82 are made in that job from the programs it has just built. The
`desktop` job stays what it was, the lints and the tests on the runner's own distribution.

- **Windows.** Both targets build and link with the LLVM MinGW toolchain and no Microsoft kit, which is what
  D-F16-20's row left to be proven. The icon and the manifest are compiled by that toolchain's resource
  compiler. One thing differs from a build with Microsoft's kit: the program imports `WebView2Loader.dll`,
  Microsoft's loader for the system's web-view runtime, where that kit would link it in. The loader is the one
  the `webview2-com-sys` crate carries for each architecture; the installer places it beside the program (F17
  D-F17-82), and A-F16-14's check of imported libraries allows that one name and no other beyond the system's.
  Shipping a library of Microsoft's is the unusual thing AGENTS.md rule 9 asks to be recorded: Q-F16-10.
- **Linux.** Each target builds in a container of its own of the glibc floor's distribution, the two side by
  side: x86-64 against the distribution's development packages, ARM64 against the same packages from its ports
  archive with the distribution's own ARM64 cross-compiler as the linker, each with a Rust toolchain installed by
  a pinned `rustup`. One container cannot hold both: the development packages of the two architectures replace
  each other. Both programs hold the glibc floor.
- **macOS.** Not built (Q-F16-3).

**D-F16-33 — The shell says the release's version.** The shell compared Fire's version with its package's, so a
shell of an `edge` or `beta` release (`0.3.0-edge.<n>`) would have called itself older than the `fire` beside it
and started itself again after every start. Its build script now stamps `FIRE_BUILD_VERSION` as `fire`'s does,
with the same rule for a value it does not take, and `--version`, the About page and D-F16-16's comparison read
that.

**D-F16-34 — From an AppImage, the file that starts the shell is the AppImage.** The program's own path is
then inside a folder that ends with it. The sign-in entry, and the start of itself after an update, name the
file `APPIMAGE` gives when it is an absolute path to a file and the program is inside the folder `APPDIR`
names: a program started from another AppImage inherits both, so the folder is what says the file is its own.
`fire` is still found beside the program, and the entry point finds its folder by its own path, not `APPDIR`.

- **A-F16-17** (D-F16-33) Built with `FIRE_BUILD_VERSION`, the program's `--version` says that version: the
  pipeline runs the Linux x86-64 program in its build container, and F17 A-F17-38's AppImage says the same of
  the `fire` beside it.

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F16-1** | Should the shell keep the window's size and place between runs? | No: it would be a file of the shell's to write, keep and remove, for little. Revisited if people ask. |
| **Q-F16-2** | Which name does the operating system show for the application, and does it carry the ™ sign? | "Ever Fire", without the sign, in the application's name, the Start menu, the Dock and the window's title; "Ever Fire™" and the trademark sentence on the about page and in the installer's text. |
| **Q-F16-3** | A Mac to build, sign and notarise the macOS desktop app, and the Apple developer account it signs with. | Not built until one exists (D-F16-20). On macOS, `fire` and the page in a browser are the product. |
| **Q-F16-4** | May a Linux bundle carry WebKitGTK and GTK (LGPL) inside it — the single-file format would — with what that licence then asks of us? | No: the Linux shell uses the distribution's libraries, and a desktop without WebKitGTK 4.1 runs `fire` with the page in a browser. Packages that declare the libraries as dependencies are F17's choice. F17's AppImage (D-F17-32) carries neither library under this default and runs only where the distribution has them. |
| **Q-F16-5** | May the Windows installer carry or fetch Microsoft's WebView2 runtime installer? | No: the shell uses the runtime the system has. Where it is missing the shell cannot show its window; it opens the page in the system's browser (`fire open`) and says where the runtime comes from. |
| **Q-F16-6** | The icon and its four tray forms. | Drawn from the Ever mark the docs site already uses (`apps/docs/static/img`), plain, one shape per form. |
| **Q-F16-7** | Should the app be offered in an operating system's application store? | No in v1: direct download from the release host, as F17 publishes it. A store's review and sandbox are each a decision of their own. |
| **Q-F16-8** | Should the shell offer to start the service when the person quits the shell after stopping it? | No: Quit does one thing (D-F16-17). Stopped stays stopped until the person starts it, or signs in again with start at sign-in on. |
| **Q-F16-9** | Should a notification name the model that stopped? | No (D-F16-12): fixed words, readable on a locked screen. The page names it. |
| **Q-F16-10** | May the Windows installer carry `WebView2Loader.dll`, Microsoft's loader from its WebView2 kit, as the `webview2-com-sys` crate ships it, and under which notice? A build with Microsoft's kit links the same loader into the program instead. (maintainers, legal; with F20's RC-P6) | Carried (§7.2): without it the program the pipeline builds does not start. The notice it needs is settled with RC-P6. |
