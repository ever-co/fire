---
title: "Releases, updates and the service"
description: "What a release of Ever Fire is and how it is signed, how Fire checks for a new one and what it sends when it does, which keys it trusts on which channel, and the per-user service that starts Fire's server when you sign in."
sidebar_position: 13
---

Fire updates itself from signed releases, and runs its server as a service of your own account so that it is there
after you sign in. This page is what a release is, what Fire checks before it trusts one, and how the service is
registered and removed.

:::note[Status: in development]

Releases are built for every change, each a pre-release; `beta` and `stable` get one only when the maintainers merge
into `stage` or `main`. `edge` is signed with a development key built into Fire, and `beta` and `stable` with the
release key. A `beta` or `stable` release made before that key existed is unsigned, and Fire refuses it unless you ask
for an unsigned release from a folder.
The release host answers only a request that carries a token, and Fire's own check sends none, so it cannot reach a
release over the network; updating is proven today with releases read from a folder (`--from`). `fire update`,
the dashboard's **Install** and the server's own check all work as this page says.

:::

## What a release is

A release is one build of one commit, on one channel: `edge` from `develop`, `beta` from `stage`, `stable` from
`main`. Its **sequence** is the number of commits behind it, so it only rises, and its **version** names the channel:
`0.7.0-edge.1204`, `0.7.0-beta.1300`, `0.7.0`. A build of your own is `0.7.0-dev`, which every release of the same
number is newer than.

Two documents describe a release, each signed, each with its **payload** beside it — the exact bytes the signature
covers:

| Document | Lists |
|---|---|
| `release.json` | the programs: `fire`, `fire-helper`, and on Windows `fire-launch.exe`, with the size and SHA-256 of each |
| `bundles.json` | the packages and installers, with the SHA-256 of the `release.json` each carries |

Each channel has a **pointer**, `latest.json`, that names its newest release. It is not signed and need not be:
everything it names is checked against the two signed documents.

## What Fire checks

In this order, and a release that fails one is refused with its [reason code](/reason-codes#why-a-release-of-fire-was-refused):

1. the pointer is Fire's and of the channel you follow;
2. `release.json` is the document the pointer names, in a form this build reads;
3. it is signed by a key this build trusts **for that channel**;
4. its sequence is not below the highest this computer has already verified on the channel — so an older signed
   release can never be served to it again;
5. its version is newer than the one running;
6. your system is not older than the release needs;
7. it has the programs for your computer.

A signature by a key Fire does not know is ignored; a signature by a key it trusts that does not hold refuses the
release outright.

**Which keys.** The keys are built into `fire`. The development key signs `edge` only, and is trusted on `edge` only;
the release key signs `beta` and `stable`, and is trusted on every channel.

**What a check sends.** A check asks for the channel's `latest.json`, and the documents only when there is something
new. It sends no identifier of your computer or of you: no cookie, no id, no version — the `User-Agent` is
`ever-fire` — and reads no proxy setting from the environment. Your computer's target appears only in the name of a
file Fire downloads.

## fire update --check

```text
fire update --check [--channel <c>] [--from <dir> [--update-keys <dir>] [--unsigned]] [--json]
```

Checks the channel you follow (or `--channel`, which you then follow) and says what applies:

| It says | Because |
|---|---|
| the newest release | nothing newer exists |
| a release is available, and `fire update` applies it | your settings ask (`updates.mode` is `ask`, the default), or apply it by themselves (`auto_patch`, below) |
| this install does not update itself | it was installed by a package manager, or its folder is not yours to write: run the installer again |
| it cannot be applied here | your system is older than it needs, or it has no programs for your computer |

With `--json` it prints the update document, the same one the [local API](/local-api) answers at
`GET /fire/v1/update`. When a controller manages this computer (`updates.mode` is `managed`, or the machine is
attached to a controller whose policy says `updates: managed` — [Managed by a controller](/managed-mode)), Fire
does not check by itself, and only a release handed over with `fire update --from <dir>` is applied. While the
attachment holds updates, that command needs the controller's token, `--controller-token-file <file>`; without it,
or with another, it exits 47 `UPDATES_MANAGED`. Every check of a release still holds — the signature, the channel,
the floor and the health check: a controller cannot install an older Fire. `POST /fire/v1/update/check` and
`/apply` refuse every token while updates are managed.

**Checks by themselves.** While `fire serve` runs — the service, or a server you started — it checks five minutes
after it starts and every 24 hours after that, at a random minute of the following hour, while `updates.check` is
on (the default) and the mode is not `managed`. Nothing else is sent; a check that fails is shown in the status and
on the dashboard, and nothing else warns.

**`auto_patch`.** A release is applied without asking when its major and minor version are the running ones (on
`edge` and `beta` that is every new build of the same minor), it does not change how the state root is laid out,
the channel did not change, and this computer never refused it. Anything else waits for you, as with `ask`.

**For development.** `--from <dir>` reads a release from a folder — a build's `dist/`, a downloaded release — and
checks it exactly as a downloaded one. Beside it, `--update-keys <dir>` trusts the keys of a folder instead of the
built-in ones, and `--unsigned` accepts a release with no valid signature. Both are refused without `--from`; what
they accept is marked `development` or `unsigned`, and never raises the floor of step 4.

## fire update

```text
fire update [--channel <c>] [--allow-layout] [--downgrade --yes] [--from <dir> [--update-keys <dir>] [--unsigned]] [--json]
```

Applies the channel's newest release to this install, when the install may update itself (the one-line installer
or a desktop bundle installed it, in a folder that is yours to write) and no server holds the state root — stop the
service first (`fire service stop`), or end `fire serve`. In order:

1. the release is checked as above;
2. its programs are downloaded into `update/staged/` under the state root, each held to its size and SHA-256;
3. the new `fire` is run once — it must say it is the release's, read your state root, and answer itself — and a
   release that cannot is refused, with nothing changed;
4. the programs are replaced in the install's folder: the old ones are kept in `update/previous/`; on Windows a
   running program is renamed aside (`.fire.exe.<version>.old`) and removed at the next update. A failure part-way
   puts back what was replaced;
5. `install.json` names the new release, and `update/history.jsonl` the attempt.

A release that changes how the state root is laid out is applied only with `--allow-layout`, and the documents it
may change are kept for a rollback. A release that is not newer is installed only with `--downgrade --yes`. The
service, or a server started by hand, runs the new release once it is started again.

## fire install

What the installers run once they have placed the files:

```text
fire install --method script|desktop --release <release.json> [--channel <c>] [--unsigned] [--no-service]
```

It checks that the program running is the one the release lists for this computer and that the release is signed,
creates the state root if there is none, writes the **install manifest** `install.json` — how Fire was installed,
which release, and the digest of each program — registers the service, and raises the floor. Run again, it changes
nothing. If the service cannot be registered, Fire is installed all the same and the command exits 48; `fire service
install` tries again.

| Installed by | `install.json` |
|---|---|
| the one-line installers, a package's installer | beside `fire.exe` on Windows; `<prefix>/share/ever-fire/install.json` on Linux and macOS |
| a Linux `.deb` or `.rpm` package | `/usr/share/ever-fire/install.json`, for every user; such an install never updates itself — your package manager does |
| a desktop bundle | the Windows installer: beside `fire.exe`. The AppImage, and a macOS bundle once one is built: in the state root's `update/`, written when the app installs Fire at its first start, which is not built yet |

## The server's own update

The dashboard's **Install**, and `auto_patch`, apply a release through the running server. The server checks the
release as above, stages and tries the new `fire` as `fire update` does, and swaps the programs; while it does,
its state is `updating`.

- **With the service registered**, the new release goes **on probation**. The release before it starts a small
  watcher outside the service and the server ends; the service starts the new release, which must answer and serve
  what it served before. If it does so before the deadline and the third exit, it commits itself and probation
  ends. Otherwise the watcher restores the previous release (`UPDATE_ROLLED_BACK`, exit 18).
  Where the service manager reports restarts, the third restart triggers rollback even if the new release
  first answers successfully on that same check. On Windows the watcher counts the exits it sees and uses
  the deadline if it misses them.
- **Without a service** — a `fire serve` you started by hand — the update is applied and the status says a restart
  is needed: start `fire serve` again to run the new release.

Every attempt, and how it ended, is a line of `update/history.jsonl` under the state root.

## The service

Fire's server runs as a service of **your account**, started when you sign in — no administrator is needed:

| | Windows | Linux | macOS |
|---|---|---|---|
| What | a scheduled task in your name, at sign-in | a systemd user unit | a launchd agent |
| Name | `\Ever\Fire` | `ever-fire.service` | `co.ever.fire` |
| Runs | `fire-launch.exe serve --service`, so no window opens | `fire serve --service` | `fire serve --service` |
| Restarts | three times, a minute apart | ten seconds after a failure | ten seconds after a failure |

```text
fire service install [--no-start] | uninstall | start | stop | restart | status [--json]
```

`install` registers the service and starts it, and `start` starts it; both wait until its server answers, or says
why it cannot run, for at most a minute. `status` says whether it is registered and runs, and why its server cannot
run when it says so. On an account without a service manager — some remote logins on Linux, a Mac with nobody signed
in at the screen — every sub-command refuses with `SERVICE_MANAGER_UNAVAILABLE` before it changes anything, and you
run `fire serve` yourself. On Linux the service stops when you sign out unless lingering is on; `status` says which.

`stop` ends the server in order on every system: a run it carries is cancelled and every engine is stopped before it
exits. On Windows the command first asks the server to end, as [`fire stop`](/cli#fire-stop) does, and then ends the
task; `fire-launch.exe` and everything it started end together, so a server that did not answer is ended too. `stop`
returns once no server of the state root answers, and says so with `SERVICE_STOP_TIMEOUT` when one still does after
30 seconds. [`fire uninstall`](/installing) stops the service the same way, and takes nothing back while a server of
the state root still runs.

The service's server writes its first line, and anything that stops it, to `logs/serve.log` under the state root
(three files of 10 MiB at most). When another process holds the state root, it waits instead of failing. When no
restart could help — there is no state root, it was written by a newer Fire, or you cannot read it — it says so there
and ends without an error, so the service is not restarted in a loop.

### For the whole computer: `--scope system`

A machine-wide install — the kind a [controller](/managed-mode) makes — has a service of the machine's instead,
started at boot as the system's administrator account (root, or `LocalSystem` on Windows), because it carries the
controller's setups, whose system steps need one. Only an administrator installs, starts, stops or removes it;
anyone else is refused with `SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR` (exit 6) before anything changes. Because it starts as
the administrator whenever the computer does, the `fire` it starts must lie where only an administrator writes: install
it with `sudo ./install.sh --prefix /usr/local` (`--prefix /opt/ever-fire` on a Mac where your account owns `/usr/local`)
or `.\install.ps1 -Scope Machine`, and run the commands below with that one. A `fire` in your own folders is refused with
`SYSTEM_SERVICE_PROGRAM_REPLACEABLE` (exit 6), and nothing changes.

| | Windows | Linux | macOS |
|---|---|---|---|
| What | a Windows service, as `LocalSystem` | a systemd system unit, as root | a launchd daemon, as root |
| Name | `EverFire` ("Ever Fire") | `/etc/systemd/system/ever-fire.service` | `/Library/LaunchDaemons/co.ever.fire.plist` |
| Runs | `fire-launch.exe --service-control serve --service --scope system` | `fire serve --service --scope system` | `fire serve --service --scope system` |
| Restarts | after a minute, three times, also when Fire exits with an error | ten seconds after a failure | ten seconds after a failure |

```text
fire install --scope system --method script --release <file> [--headless --attach-request <file> --controller-token-out <file>]
fire service install|uninstall|start|stop|restart|status --scope system
fire uninstall --scope system [--purge --yes]
```

A machine-wide install updates itself when the process that applies the update may write its folder — the
machine's service, or a controller's command run as an administrator; a person who may not gets notices. Under
managed updates the controller stops the service, applies the release with `fire update --from` and its token, and
starts the service again.

Not yet run on real hardware: the unit, the property list and the service's registration are proven by Fire's
tests against the exact files and commands each system's tools get, and every command over a stand-in of the
machine; the runs on real machines wait for test machines.

## Where it is proven

The documents, the signatures, the floors and every refusal are proven by Fire's tests with throw-away keys. The
pipeline updates one `edge` build to the next in folders of its own, and refuses a release that cannot start. On a
Windows machine, in a scratch folder, a running `fire.exe` is renamed aside and replaced by the next release, and a
release whose program ends at once is refused before anything is replaced.

The unit file, the property list and the task document are compared with fixture files, and registering,
starting, stopping, reading the status and the probation's watcher are proven against a recording stand-in for the
service manager. Each runs on a real Linux desktop, a Mac and a Windows sign-in only on a test machine, which the
project does not have yet.
