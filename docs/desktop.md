---
title: "The desktop app"
description: "Ever Fire's desktop app: a window on the page Fire serves, an icon by the clock, notifications when Fire needs you — and nothing Fire itself does not do."
sidebar_position: 13
---

The desktop app puts the page Fire already serves — [Setup](/setup-view) and [the dashboard](/dashboard) — in a
window of its own, keeps an icon by the clock, starts and stops Fire, and tells you when Fire needs you while no
window is open. It holds no logic of Fire's: everything it knows comes from the `fire` program beside it, and
everything it changes goes through that program.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. The pipeline builds the app for Windows and Linux, on x86-64 and ARM64, and makes one
file to install for each ([below](#installing-it)); every build is a pre-release. The app was run once on Windows
x86-64 in development mode (below), with no person at the screen: Fire started as its child, the window held its
own session and the app wrote only its log. The window's pixels, the icon and its menu, a notification, and a link
opening in the browser have not yet been looked at by a person. Linux and Windows on ARM64 are still to be run on
machines of their own. The macOS app waits for a Mac to build, sign and notarise it on, with the code-signing
certificates. The Windows installers of `stage` and `main` builds are signed by the publisher, Ever Co. LTD; those
of every other build are not.

:::

## Installing it

Each release lists one desktop file per system and processor in its `bundles.json`, beside the packages:

| System | File | What it is |
|---|---|---|
| Windows x86-64, ARM64 | `Ever-Fire-<version>-<x86_64 or aarch64>-setup.exe` | an installer for your own account; it asks for no administrator |
| Linux x86-64, ARM64 | `Ever-Fire-<version>-<x86_64 or aarch64>.AppImage` | one file: make it executable and run it |
| macOS | not built yet | it needs a Mac, and the certificates to sign and notarise it |

**Windows.** The installer places the app, `fire`, its helper and its launcher in
`%LOCALAPPDATA%\Programs\Ever Fire` — the folder [the script installer](/installing) uses, so the two are one
install — then runs `fire install`, which checks `fire` against the release it came with, creates your state root
and registers the service that starts Fire when you sign in. A first install turns **Open at sign-in** on, an
install over one leaves it as you set it, and **Ever Fire** is added to the Start menu. Each installer refuses a
computer whose processor is not the one it was built for: on Windows on ARM64, use the `aarch64` one. An installer that is not
signed says so and asks before it goes on (silently: `/S /UNSIGNED`); Windows itself warns about a file from an
unknown publisher for the installer of an `edge` build, which carries no publisher's signature; those of `beta`
and `stable` are signed by Ever Co. LTD. The window needs Microsoft's WebView2
runtime, which Windows 11 has; the installer neither carries nor fetches it.

Removing **Ever Fire** from Windows' installed apps turns **Open at sign-in** off, asks Fire to end (`fire stop`),
runs `fire uninstall` — which removes the service and takes back what setups did
([Uninstall](/installing#uninstall)) — and removes the programs, the app's log and its window's folder. Quit the
app first: the uninstaller refuses while it is open, and it removes no program while a `fire` command of yours is
still at work. Your state root, with its models and settings, is kept. [The script installer](/installing)'s own
uninstall takes back Fire and leaves the app for this uninstaller. In a script, `uninstall.exe /S` returns before
it has finished; `uninstall.exe /S _?=<the install's folder>` waits and returns the result. If a
change made through the helper is still on the machine, the helper and its record stay, and the uninstaller says
so.

**Linux.** The AppImage holds the app, `fire` and the helper. It carries no WebKitGTK and no GTK: the window uses
your distribution's WebKitGTK 4.1, GTK 3 and status-icon library, and the file needs FUSE to start itself, or
`--appimage-extract-and-run`. `<the file> fire <arguments>` runs the `fire` inside it, which is how a service
registered from the app names a program that outlives the folder the file is mounted in. The app does not install
Fire by itself at its first start yet: **Set up Fire** on its first page registers the service. Keep the file where
you ran it from; the service names that path. The `.deb` and `.rpm` packages do not carry the app yet.

## What it does

- **A window.** One window, "Ever Fire", on Fire's own page. It opens with a session of its own — no token is ever
  shown — and goes nowhere but Fire's page: a link to another site opens in your browser.
- **An icon by the clock.** Its shape says how Fire is: a filled circle when it serves models, a broken ring while
  it works or starts, a triangle when it needs you, a square when it is stopped. Its tooltip says the same in
  words. Pressing it opens the window (on macOS, its menu, once the macOS app is built).
- **A menu.** The state; **Open Ever Fire**; **Start Fire** or **Stop Fire**; **Open at sign-in**; **About Ever
  Fire**; **Quit**.
- **Notifications**, once each and in fixed words that name no model and no reason: a plan to review, a question,
  a restart to make, the administrator's prompt, a setup that finished or failed. None while the window is in
  front of you. Pressing a notification does not open the window yet; the icon does.
- **Its own pages**, for the moments when Fire has no page to show: **Not set up** (with **Set up Fire** and
  **Open in browser**), **Stopped** (with **Start Fire**), **Not answering** (with **Try again**), **Problem** (the
  state's sentence and, where `fire` gave one, its own sentence and exit code), and **About**.

## Quit and Stop are different

**Quit** ends the app — the window and the icon — and nothing else: Fire keeps serving the models programs on this
computer use. **Stop Fire** stops Fire itself, after asking you, and programs that use its models get no answer
until it is started again. Where Fire runs as the app's own child (below), Quit stops it too, and the menu says so.

## Two "at sign-in" switches

- **Open at sign-in**, in the app's menu: whether the app (the icon) starts when you sign in.
- **Start at sign-in**: whether Fire itself starts when you sign in, so that models answer without anything open.
  Today `fire service install` and `fire service uninstall` set it (see [the service](/updates#the-service)); a
  switch for it on the dashboard's Settings is planned.

Each means one thing. The app's switch is an entry of its own — on Windows the value `EverFireApp` under your
`Run` key, on Linux `co.ever.fire.app.desktop` in your autostart folder, on macOS the launch agent
`co.ever.fire.app` — and turning it off removes it.

## What it writes, and where

Three things, and nothing in Fire's own folder: its sign-in entry, when you turn it on; its log — at most two files
of one mebibyte, in `%LOCALAPPDATA%\Ever Fire\logs` on Windows, `~/.local/state/ever-fire` on Linux,
`~/Library/Logs/Ever Fire` on macOS — whose lines hold the app's state, the `fire` command it ran with its exit
code, and a refused address by its scheme alone, never an address, a token or a path; and the folder the window's
engine needs, which keeps no page data.

## After an update

The app has no updater of its own: Fire's updater replaces it with `fire`, from the same signed release. When the
app sees that Fire now runs a newer version than its own, it starts its own program again once, if that file is
now the new version; if it is not, it carries on, and its **About** page says the window is older than Fire.

## When there is no service manager, or no icon

Where your account has no service manager to register Fire with, the app runs Fire itself while it runs; Fire then
does not start at sign-in. A desktop that shows no status icons (GNOME, by default) shows Ever Fire as a window
only: closing it quits the app, and Fire keeps serving.

## The administrator's prompt

The app never asks for a password. When a setup step needs an administrator, the system's own prompt appears and the
app notifies you to look for it. On macOS there is no such prompt yet for a service: the page says so and gives the
command that carries the setup on from a terminal.

## Development mode

From the source tree, with a `fire` you built and a scratch state root:

```text
ever-fire-desktop --dev-root <scratch root> --fire <path to fire>
```

The named `fire` runs as the app's child on that root; `fire service` is never called, no sign-in entry is
written, and the log goes to standard error. Nothing outside the named root and the folder beside it changes.
