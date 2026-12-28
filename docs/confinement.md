---
title: "Engines kept off the network"
description: "How Ever Fire keeps the engines it starts off the network and keeps the programs a recipe runs inside their own folder, on Linux, macOS and Windows; what stays unconfined; and where to see what was applied."
sidebar_position: 15
---

Fire starts two kinds of program: the **engine** that serves a model, and the short programs a recipe **runs** to check an install — the engine's `--version`, the list of its devices. Neither needs the internet to do its job, so Fire keeps both off the network with what each system offers, and keeps a run step's writes inside its own working folder. This page is what applies on each system, what does not, and where to see it.

:::note[Status: in development]

The rules are built for all three systems and checked by tests. Their effect on a real machine is **not yet tested on real hardware** on Linux and macOS, nor is the firewall rule on Windows; on Windows, only a run step at low integrity has run on a real machine. A rule that could not be applied is always reported, never passed over in silence.

:::

## What applies

| | Linux | macOS | Windows |
|---|---|---|---|
| **An engine's network** | the kernel's Landlock rules: it may listen on its own port and open no outgoing TCP connection. Needs Linux 6.7 or newer | a sandbox profile: it may listen on its own port on the loopback address, open no outgoing connection, and not ask the system to look up a name | a rule of the Windows firewall that blocks the program's outgoing connections — only with `--max-class S3` and the helper installed, for an engine whose definition says it opens no connection |
| **An engine's writes** | not confined | not confined | not confined |
| **A run step's network** | Landlock: no TCP connection, in or out. Needs Linux 6.7 or newer | the profile: no connection, in or out | not confined |
| **A run step's writes** | Landlock: inside its working folder only. Needs Linux 5.13 or newer | the profile: inside its working folder, and the system's per-user temporary folders its own libraries write to | the program runs at low integrity: it may write its working folder and the few low folders Windows gives every such program |

The rules are Fire's own and fixed: the only values in them are the engine's port and the step's folder. On Linux they are set in the process before its program runs; on macOS the program is started through the system's `/usr/bin/sandbox-exec`.

## What the engine's definition says

Whether an engine is kept off the network follows what its definition in the knowledge base says it needs:

| The definition says | Linux | macOS | Windows |
|---|---|---|---|
| `none`: it opens no connection | kept off | kept off | a firewall rule, with the grant and the helper; otherwise not confined (`FIREWALL_RULE_ABSENT`) |
| nothing | kept off, as for `none` | kept off, as for `none` | no rule (`NETWORK_NOT_STATED`) |
| `loopback`: it talks to itself over the loopback address | not confined: the kernel's rules name ports, not addresses (`LOOPBACK_BY_PORT`) | kept to the loopback address | no rule, until a machine has shown that the firewall leaves loopback traffic alone (`LOOPBACK_UNPROVEN`) |
| `any`: it needs the network | not confined (`NETWORK_NEEDED`) | not confined (`NETWORK_NEEDED`) | not confined (`NETWORK_NEEDED`) |

A run step is kept off the network whatever the engine's definition says.

### A tool that builds a Python environment

A recipe's `py_env` step starts the tool its runtime article names to build a Python environment from a
hash-locked list. The tool fetches the list's packages and checks them against the list's hashes itself, so it
is **not** kept off the network (`NETWORK_NEEDED`). Its writes are confined exactly as a run step's are: it builds
the environment inside its own working folder, with its cache there too, and Fire moves the finished folder
into place under `envs/` with a record of every file it holds. The environment's interpreter is then checked
before every start of an engine that runs it, as an unpacked engine's program is.

### An engine that runs as a container

On Linux an engine may run as a container. Its processes are the container runtime's, not Fire's: Fire
applies none of its own rules to them (`NOT_ASKED`), and its network is the runtime's default one
(`CONTAINER_NETWORK`). Its one port is published on the loopback address only, and it is given the model's
file to read and its own folder to write, nothing else of the machine. A container is never started on
Windows or macOS, where it would run inside a machine the runtime manages.

Where its server asks for a key, Fire makes one for each start and hands it over in a file (the key alone, or a line of
the server's settings file) or in a variable of the container, never in the runtime's command line, which every account of
the machine can read. While the container is there, whoever may ask the runtime about its containers can read that
variable. For Docker that is the administrator and the `docker` group, which has the administrator's rights; for Podman
it is the account the containers belong to.

### The firewall rule on Windows

Windows offers no way for a program you start to keep another off the network, so Fire adds a rule to the system's firewall — a change for the whole machine, which needs an administrator. A setup made with `--max-class S3`, with the helper installed, adds it right before the engine is first started, for an engine whose definition says `none`; it blocks that engine program's outgoing connections, by its path, whichever instance runs it. Its name is `Ever-Fire-` and a number made from the program's path. [`fire undo`](/cli#fire-undo) removes it through the helper, and asks for an administrator again. Whether the rule is in place is read at every start of the engine. See [Administrators and restarts](/approvals-and-restarts).

### A run step's folder on Windows

A program at low integrity may write only where the folder is labelled low. Setting that label needs the right to change the folder's owner, which a folder on a second drive usually does not give your account — there every signed-in account may only modify. So before a step runs, Fire gives the folder it made for the step an access list of its own — your account, SYSTEM and the Administrators group, full control, as in your profile folder — and then labels it low. That works on any NTFS volume, whatever the state root's own access list says.

### When a step cannot be confined

If the step's folder still cannot be labelled, the step is refused with `CONFINEMENT_UNAVAILABLE`, and the program is not started at all — Fire never runs it unconfined instead. The message names the folder, what it lacks and the fix:

- **The volume keeps no access lists** (it is not NTFS, for example a FAT or exFAT drive): put the state root on an NTFS volume with `--state-dir`.
- **Your account may not change the folder's access list**, or **may not set its label**: put the state root in a folder your account creates and owns, or give your account full control of it.

## For the whole machine

When Fire is installed for the whole machine (`--scope system`), its server runs as the administrator account, and
the engines it starts run as an account of their own: `ever-fire` on Linux, `_everfire` on macOS and
`EverFireEngine` on Windows, made by `fire install --scope system` and removed by `fire uninstall --scope system`.
It cannot sign in: on Linux and macOS it has no password, no shell and no home; on Windows its password is random
and kept nowhere, it is hidden from the sign-in screen, and it is denied every sign-in but the batch logon the
service starts engines with. Before each start Fire makes sure that the engine can:

- **write** only its own folders inside its instance's folder — home, cache, configuration, data and temporary —
  and read the secret it is given;
- **read** the engines and the models, and never write them;
- **pass through** the state root to these, and nothing more: the settings, the tokens, the runs and Fire's own
  records of the engine are the administrator's alone.

`pid.json` names the account the engine runs as (`"account": "ever-fire"`), and the instance's `supervisor.log` says
`runs as ever-fire`; `fire status` shows it on a `runs as:` line, and so do the local API (`account`) and the
engines page of the view. If the account is missing, Fire refuses to start the machine's engines.
The supervisor log names the commands that can restore the account. An administrator can run
`fire install --scope system` or `fire service install --scope system`.

On Linux and macOS, whatever Fire does to these folders as the administrator — giving one to the account, sharing
one, taking one back — it does to what it has opened, never to a path it looked at earlier, and it follows no link
on the way. A link that something running as the account puts in an entry's place changes nothing anywhere else on
the machine.

A run step's program and the tool that builds an engine's Python environment run as the account too: their working
folder is the account's while they run and is given back to Fire before Fire reads or moves anything in it, and a
build whose folder holds a file the account did not make (a hard link) is refused (`PATH_REFUSED`). The step's
record says `account`. A container engine is started by its runtime with the account's user and group
(`--user`), its home inside its own folder; an image that only runs as its own user fails its start. A `container`
step is started the same way: the folders it only reads are shared with the account, the ones it may write are the
account's while it runs and are given back to Fire when it has ended. What was in such a folder before the step
stays Fire's; if a file of another account's appears in it while the container runs, the step fails
(`PATH_REFUSED`), and a hard link among them is taken out of the folder — the file it names keeps its other name.

On Linux a card's device files often belong to a group — `render` and `video` for AMD's and Intel's cards. The
install puts `ever-fire` in those of the two the machine has (`engine_account.device_groups` in its `--json`), and
an engine, a step or a container as the account is given exactly those groups beside its own, and no other group
the account may be in. An account that was already there is not changed: put it in the groups yourself if its
engines are to reach such a card. Where the system refuses to set those groups — a user namespace that denies
`setgroups` — the start is refused (`SPAWN_REFUSED`): nothing runs as the account in the groups of Fire's own
account.

On Windows the same is done with access lists: the account may modify its own folders, read and run the engines and
the models, and pass through the folders above its own; the state root's own list stays `SYSTEM` and the
Administrators group alone. The service logs the account on without a password and starts the engine with its
token. Only the service can: a `fire serve` an administrator starts by hand at system scope is refused the start
(`SPAWN_REFUSED`). This is built and tested as data; it has not yet been run on a Windows machine.

## What stays unconfined

- **Reading.** Neither an engine nor a run step is kept from reading what your account can read — for the whole
  machine on Linux and macOS, an engine reads nothing of the state root but what its account is given.
- **An engine's writes.** An engine writes where it needs to; that is not confined on any system (`NOT_ASKED`).
- **Other protocols on Linux.** The kernel's network rules cover TCP; UDP and the rest are not confined (`TCP_ONLY`).
- **A run step's network on Windows** (`NETWORK_NOT_ON_THIS_SYSTEM`), and an engine without the firewall rule there.
- **An older system.** A Linux kernel older than 5.13, or with Landlock switched off, confines nothing (`LANDLOCK_UNAVAILABLE`); one older than 6.7 confines writes and not the network (`LANDLOCK_NO_NETWORK`). A Mac without `/usr/bin/sandbox-exec` confines nothing (`SANDBOX_TOOL_MISSING`). The engine or the step is still started, and the code says what was missing.

## Where to see it

- **Before anything starts**, [`fire plan`](/cli#fire-plan) shows on each `run` and `service` action how this system will confine it: `confined network: none, writes: low_integrity (NETWORK_NOT_ON_THIS_SYSTEM, LOW_FOLDERS)`. That is what the system is expected to apply.
- **After a step has run**, its result in the run's journal records what was applied.
- **While an engine runs**, [`fire status`](/cli#fire-status) shows it on the `confined:` line of each instance — `network: landlock, writes: none (NOT_ASKED, TCP_ONLY)` — as the Fire that started it recorded what it applied, never what it meant to. With `--json` it is the `confinement` field. A record written by an older Fire says `not recorded`.

The words are: `landlock` (Linux), `profile` (macOS), `firewall` and `low_integrity` (Windows), and `none`. Each code after them names one way the confinement is less than whole; [Reason codes](/reason-codes#confinement) lists them all.
