---
title: "Installing and uninstalling"
description: "How Ever Fire and its helper are installed from a package on Windows, Linux and macOS, where each file goes, why the helper lives where only an administrator can change it, and how uninstall takes back what setups did first."
sidebar_position: 12
---

Ever Fire is one program, `fire`, and a second, smaller one, `fire-helper`, which carries out the few changes that
need an administrator — a system package, a driver installer, a setting for every user — one at a time, each behind
your system's own prompt. This page is how both are installed from a package, and removed again.

:::note[Status: in development]

Packages, Linux `.deb` and `.rpm` packages and the one-line installers are built for every change, for six
targets. Each build is a pre-release; `beta` and `stable` get one only when the maintainers merge into `stage` or `main`.
`edge` builds are signed with a development key that Fire trusts on `edge` only. `beta` and `stable` builds are
signed with the release key. One made before the key existed is unsigned: say so to the installers (`--unsigned`,
`-Unsigned`); their Windows programs are signed by the publisher, Ever Co. LTD. The desktop app has files of its
own to install, a Windows installer and a Linux AppImage, built with every change as well: see
[The desktop app](/desktop#installing-it). Its macOS file waits for a Mac and the code-signing certificates.

:::

## What a package holds

One archive per system and processor: `.tar.gz` for Linux and macOS, `.zip` for Windows. Inside one folder:

| File | What |
|---|---|
| `fire`, `fire-helper` (`.exe` on Windows) | the two programs |
| `fire-launch.exe` (Windows) | what the service starts, so that no window opens |
| `install.sh` (Linux, macOS), `install.ps1` (Windows) | the installer, which also uninstalls |
| `co.ever.fire.helper.policy` (Linux) | the action your system's prompt (`pkexec`) shows for the helper |
| `release.json` | the release's manifest: the size and SHA-256 of every program |
| `LICENSE` | Apache-2.0 |

The installer checks each program against `release.json` before it places anything, and refuses a file that differs
by a single byte.

## Where each file goes

| | Windows | Linux | macOS |
|---|---|---|---|
| `fire`, for you (the default) | `%LOCALAPPDATA%\Programs\Ever Fire\fire.exe` | `~/.local/bin/fire` | `~/.local/bin/fire` |
| `fire`, for every user | `%ProgramFiles%\Ever Fire\fire.exe` (`-Scope Machine`) | `/usr/local/bin/fire` (`--prefix /usr/local`) | the same |
| `fire-helper` | beside `fire.exe` | `/usr/libexec/ever-fire/fire-helper` | `/usr/local/libexec/ever-fire/fire-helper` |
| the polkit action | — | `/usr/share/polkit-1/actions/co.ever.fire.helper.policy` | — |

Neither installer changes your `PATH` by itself: `install.sh` prints the line to add, and `install.ps1 -AddToPath`
adds the folder to your own `Path`.

## The Linux packages

For the two Linux targets the pipeline also builds a `.deb` and an `.rpm` package. Each places `fire` in
`/usr/bin`, the helper in `/usr/libexec/ever-fire/`, the polkit action, and `release.json` and `install.json` in
`/usr/share/ever-fire/` — an install for every user of the computer. A package runs no script of its own when it is
installed: it registers no service (each person who wants one runs `fire service install`), and it never updates
itself — your package manager does. Removing the package removes its files; run `fire uninstall` first to take back
what setups did.

## Why the helper is not in your home folder

The helper runs as an administrator after you approve one prompt. If it sat in a folder your own account can write,
any program running as you could swap it for something else, and your approval would then run that. So on Linux and
macOS Fire uses a helper only where no account but root can change it — the file and every folder above it — and
`install.sh` places it there only when you ask, with `--helper`, through `sudo`. Without it Fire works as before;
a setup simply does not plan the steps that need an administrator. What those steps are, and how your system asks
for an administrator through the helper, is on [Administrators and restarts](/approvals-and-restarts).

On Windows the system's prompt names the program's publisher from its signature. The Windows programs of `beta` and
`stable` builds are signed by **Ever Co. LTD**, with a timestamp, when the pipeline builds `stage` and `main`, so the
prompt names Ever Co. LTD; `install.ps1` refuses such a program whose signature does not hold or names another
publisher. `edge` builds are not signed this way, so for them the prompt says "unknown publisher" — which is true of
those builds. Fire itself will also check that the helper carries the same publisher as `fire.exe` before it asks;
that check is still to be built.

## Signatures on macOS

No macOS program is signed by its publisher yet. The pipeline can sign both programs as EVER CO. LTD and have Apple
notarise them, and waits for the certificate and for Apple's side of the account. A `stable` release is not published
until then. A `beta` one may come out before, with macOS programs that are not signed.

- With the one-line installer, or when Fire updates itself, macOS shows nothing either way: it checks files that
  carry its quarantine mark, and those do not.
- A package you download with a browser does carry the mark. While the programs are unsigned, macOS refuses to start
  them until you allow it in System Settings, under Privacy & Security. Once they are notarised, the first start needs
  a network connection: a program that is a single file cannot carry Apple's ticket with it, so macOS looks it up
  online.

This has not been tried on a Mac yet.

## Install

Linux and macOS, from the unpacked folder:

```text
./install.sh                        # fire for you, in ~/.local/bin
./install.sh --helper               # and the helper, through sudo
./install.sh --unsigned             # only for a release that is not signed, like a build of your own
./install.sh --prefix /usr/local    # for every user
```

Windows, in PowerShell, from the unpacked folder:

```text
.\install.ps1                       # for you
.\install.ps1 -AddToPath            # and add the folder to your Path
.\install.ps1 -Scope Machine        # for every user, from an elevated PowerShell
.\install.ps1 -Unsigned             # only for a release that is not signed, like a build of your own
```

Each installer writes `installed.txt` — every file it placed — which uninstall reads, and then runs
`fire install`, which makes the program an install: it checks `fire` against the release it came with, creates
your state root, writes the install manifest `install.json` beside `installed.txt`, and registers the service that
starts Fire when you sign in ([Releases, updates and the service](/updates)). `--no-service` (`-NoService`) leaves
the service out. Where your account has no service manager, Fire is installed all the same and the installer says
so. On Windows the package also places `fire-launch.exe`, what the service starts so that no window opens.

## The one-line installer

The installer of a channel is published beside its releases, stamped with the channel, the address, and the keys Fire
trusts on it, so it needs no second file. Alone — not beside a package — it downloads instead:

```text
sh install.sh [--channel edge] [--base-url <url>] [--helper] [--no-service] [--prefix <dir>] [--unsigned]
.\install.ps1 [-Channel edge] [-BaseUrl <url>] [-Scope User|Machine] [-AddToPath] [-NoService] [-Unsigned]
```

In order: the computer's own processor (on a Mac the hardware's, so a terminal running translated on Apple silicon
still installs ARM64; on Windows the system's, not the shell's); on Linux, a C library that is not glibc, or is
older than the release needs, is refused before anything is fetched; the channel's `latest.json`, then the
`release.json` it names — its SHA-256 must be the pointer's — and its payload; where your `openssl` checks an
Ed25519 signature, the payload against the stamped keys, and a signature that does not hold refuses the release;
then each program, into a temporary file in the target folder, held to the size and SHA-256 the payload lists,
renamed into place. Running it again is how you update by hand. Where no signature can be checked here — Windows,
a system whose `openssl` is older — it says that it checked the programs against a manifest read over HTTPS from the
release host, and `fire install` checks the signature itself. The installer sends no
token: where the release host asks for one, give it the address of a copy that does not (`--base-url`).

## Uninstall

```text
./install.sh --uninstall
.\install.ps1 -Uninstall
```

In this order:

1. `fire uninstall` stops the service and removes it, and takes back what Ever Fire's setups did, newest first —
   the helper's changes through the helper, with its prompt (`fire undo --all`). If that fails, nothing is
   uninstalled, and what is left is listed. A Fire server of the state root that still runs once the service is
   stopped — one you started yourself — also stops the uninstall before anything is taken back: end it
   ([`fire stop`](/cli#fire-stop)) and uninstall again.
2. `fire-helper --open` reads the helper's ledger, which anyone may read, and lists every change it made that is
   still on the machine, for any account. If there is one, the helper and its ledger are kept, because the ledger
   is the only record of how to undo that change.
3. Otherwise the helper, the polkit action and the helper's ledger folder are removed, then everything
   `installed.txt` lists.

Your state root — models, settings, journals — is kept. See [State on disk](/state-on-disk) for where it is.

`fire uninstall` on its own takes back what Fire did and lists what is left: `--purge --yes` also removes the state
root but its model files, `--purge-models` those too, and on Linux and macOS `--remove-program` the programs the
install manifest lists. On Windows the uninstaller removes the programs after `fire uninstall` has ended, because a
running program cannot remove itself there.

## On Linux: a service of your own and signing out

Linux stops a person's own services when they sign out, unless "lingering" is on for the account. When Fire
registers its service for you, `fire service status` reads whether lingering is on and says so: if it is off, the
service stops when you sign out, and Fire offers to turn it on as one step that needs an administrator. It never
turns it on without asking. On Windows and macOS a service of your own always stops when you sign out.
