---
title: "Administrators and restarts"
description: "The safety class of every action Ever Fire takes, what you allow with --max-class, why a step needs an administrator and how your system asks for one through fire-helper, how a setup waits for a restart and carries on, and how fire undo takes those changes back."
sidebar_position: 14
---

Most of a setup happens inside Fire's own folder and needs nothing from you but the approval. Some machines need more: a runtime library installed for the whole system, a setting, a restart. This page is how Fire decides which of those it may plan, how your system asks you for an administrator, how a setup waits for a restart and carries on after it, and how all of it is taken back.

:::note[Status: in development]

Everything on this page is built and runs in the tests against a stand-in for the operating system. Nothing has been elevated or restarted on a real machine yet: on every system it is **not yet tested on real hardware**. With the knowledge base as it is today, the steps that need an administrator are a system runtime an engine build loads, where the probe finds it missing — the Visual C++ runtime on Windows, the Vulkan loader on several Linux distributions (see [Platforms](/platforms)) — and the firewall rule that keeps an engine off the network on Windows (see [Engines kept off the network](/confinement)).

:::

## Every action has a safety class

Every action of a plan shows its class (`class S1`):

| Class | What it may do |
|---|---|
| `S0` | read only: a check of the engine, a look at the system |
| `S1` | write inside Fire's own folder and model store, and nowhere else |
| `S2` | a change outside Fire's folder that stays inside your own profile and can be reversed — a setting of your own account |
| `S3` | a change that needs an administrator: a system package, a driver or runtime installer, a system service, a setting for every user, a rule of the system's firewall |
| `S4` | a disruptive change: a restart, a sign-out, stopping software Fire did not start |

The class is computed by Fire from what the action does. A release that states a lower class for a recipe than Fire computes is refused (`SAFETY_CLASS_UNDERSTATED`).

## What you allow

`--max-class` is the highest class a plan may hold, on [`fire plan`](/cli#fire-plan) and [`fire setup`](/cli#fire-setup):

| Value | Allows |
|---|---|
| `S2` (the default) | changes Fire makes as you, in what is yours |
| `S3` | also changes that need an administrator. The system still asks, once per action |
| `S4` | also a restart |

Without the flag, nothing above `S2` is planned. Where a recipe has a better variant that needs more, the plan takes the one that does not and says which variant `--max-class S3` (or `S4`) would select instead — so `fire plan --max-class S3` shows what a grant would change before you give it. Where the only way a recipe has to your machine needs more, the choice is kept out with `CLASS_NOT_ALLOWED` rather than "no variant applies", and the line ends with the grant and the variant it would select (`A grant of S3 selects …`).

With the grant, each step that needs an administrator says so in the plan, with the reason (`needs an administrator: …`): which of the recipe's variants need none and what they would give up, or that none of them can be used on this machine. The plan's totals count the actions that need one. The class you grant is written into the approval, so a run that is carried on later has it; an action above what was approved is refused before it starts (`CLASS_NOT_ALLOWED`, exit code 16).

The review says both things an approval asks of you, so that nothing that draws it has to count them: `grant`, the class the plan was made at, and `consents`, each consent the approval needs — once each, in the order the plan first needs it — with the numbers of the actions that need it, and the alternates the plan lists whose own actions need it, because an approval covers those too. `fire plan --json` prints them, and the local API serves them with the run's review (`GET /fire/v1/runs/{run_id}/review`). A review written by an earlier version has neither; read that as not stated, never as `S2` or as no consent. When the plan is approved, the run's journal says so with the class and the consents given — the event `approved` of `fire setup --events ndjson` and of the local API's stream.

A change of class `S2` — a setting of your own account — is made by Fire as you. It needs no administrator and shows no prompt, and it has an undo record like every other change.

## How your system asks for an administrator

Fire itself never runs as an administrator and never sees a password. The one program that does is `fire-helper`, which carries out **one** action per start, behind your system's own prompt:

| System | How you are asked |
|---|---|
| Windows | the system's elevation prompt, for `fire-helper.exe` |
| Linux | the system's administrator prompt (`pkexec`, with the action that `install.sh --helper`, or the `.deb` or `.rpm` package, puts in place); where none can be shown, `sudo` on the terminal |
| macOS | `sudo` on the terminal |

On Linux and macOS, when Fire already runs as root, the helper starts without a prompt and makes the same checks.

Just before it starts the program that asks, Fire writes down how you are asked — `system` for the system's own prompt, `terminal` for `sudo` on the terminal — so that whoever follows the run is told where to look: the event `elevation_requested` of [`fire setup --events ndjson`](/cli#fire-setup) and of the [local API's stream](/local-api). When a Linux machine has no prompt to show and Fire falls back to `sudo`, it says `terminal` again. When nobody is asked, nothing is said.

Before it changes anything, the helper checks for itself what it was handed: it verifies the knowledge-base release the action comes from with the keys built into it (`RELEASE_NOT_VERIFIED` if it cannot), works the step out again from the values the recipe allows, copies and hashes every file before it runs one, and reads the machine again — if what the action would change is no longer what Fire recorded before it, nothing is done (`BEFORE_CHANGED`). What it did, and what was there before, goes into the helper's own ledger, which only the helper writes.

If you decline the prompt, nothing of that action happens and the command exits 17 with the reason `ELEVATION_DECLINED`. If no prompt can be shown — no prompt for an administrator in this session and no terminal — it exits 17 with `ELEVATION_UNAVAILABLE`. Either way the run is kept: the next `fire setup` carries it on from that action.

On Linux and macOS the helper is used only where your own account cannot change it: beside `fire` or in the system's place for it, owned by the administrator, so that a program running as you cannot swap it for something else your approval would then run. On Windows an install for you alone keeps the helper beside `fire.exe`, in a folder of your own account, and the prompt is what tells you whose program it is: for `beta` and `stable` builds it names **Ever Co. LTD**, so approve only a prompt that does. `edge` builds say "unknown publisher". An install for every user of the computer (`install.ps1 -Scope Machine`) keeps it where only an administrator writes. Without a helper installed, nothing that needs one is planned. [Installing](/installing) says where it goes and how.

On Windows the helper checks its own folder below `%ProgramData%\Ever\Fire` before it does anything. Fire uses the machine data folder registered by Windows, including when it is on another drive. Changing `ProgramData`, `SystemDrive` or `FIRE_STATE_DIR` in a terminal cannot move the helper's ledger. If Fire cannot find the registered folder, it stops.

Any account on the computer can make folders in `%ProgramData%`. The helper stops and names a folder if a non-administrator owns it or an item in the helper's folder. If you know where the item came from, move it away. Otherwise, have an administrator look at it first. Then start setup again and let Fire make the folders.

If the helper cannot confirm that only administrators may write to its folder and files, it stops before using the ledger. An old permission for another account can survive setup. Ask an administrator to inspect permissions on the named path and its children before trying again.

On Windows, `install.ps1 -Uninstall` removes the machine ledger only when an administrator runs it and the helper confirms that every change has been undone. It leaves the ledger in place if the helper is missing or the folder contains a link, an unexpected owner or an unfamiliar file.

## Restarts

Some changes take effect only after a restart, or after you sign out and in again: an installer that says so when it ends, a kernel module's option, a boot parameter, a change of group membership. A plan counts the actions that may need one. When an action needs the computer to restart, or you to sign in again, the run:

1. says so, and which action waits;
2. sets a **one-time resume** in your own profile, never for the whole machine;
3. enters the state `WAITING_REBOOT` and exits with code 12, `reboot_needed`.

Restart when it suits you. After you sign in again the resume runs `fire setup --resume <run>` once, and the setup carries on from the action that waited. Fire knows a restart happened by the boot's own identity — the kernel's boot identifier on Linux, the time the machine started on Windows and macOS — so a run started again on the same boot says once more that it waits, does nothing, and exits 12. After the restart it removes the resume and goes on.

| System | Where the one-time resume is |
|---|---|
| Windows | a value `EverFireResume_<run>` under your own `RunOnce` key, which the system removes before it runs it |
| Linux | an autostart entry `co.ever.fire.resume-<run>.desktop` in `~/.config/autostart` (or `$XDG_CONFIG_HOME/autostart`); set only in a desktop session — elsewhere none is set and you run `fire setup` yourself |
| macOS | a login item `co.ever.fire.resume.<run>.plist` in `~/Library/LaunchAgents` |

The resume is a convenience. The run is carried on from its own files, so `fire setup`, or `fire setup --resume <run>`, does the same whether a resume ran or not.

### Who restarts the computer

Fire never restarts the computer unless you ask, and only with `--max-class S4`. `--reboot` says what happens when a run reaches a restart:

| Value | What happens |
|---|---|
| `ask` | asks at the terminal whether to restart now; anything but yes leaves it to you. The default when there is a terminal |
| `later` | never restarts; you restart when it suits you. What happens when there is no terminal |
| `now` | asks the system to restart, after the system's own notice. Needs `--max-class S4` |
| `delegate` | a [controller](/managed-mode) restarts the computer in its own window. No resume is set in your profile: Fire's service carries the run on when it starts after the restart, or the controller asks for it. The default while an attachment's policy says `reboot: delegate` |

The restart itself goes through the helper, like every other change that needs an administrator. Only a restart that is a step of the plan is carried out this way; after an installer or a setting that takes effect at the next start, the run waits and you restart.

### Carrying a run on

`fire setup` on a state root whose newest approved run is not finished carries that run on. `fire setup --resume <run>` carries on exactly that run — one that was interrupted or that waits for a restart — and cannot be given with `--new`, `--intent`, `--model` or `--workload`: the run keeps what it was started with. The class and the consents granted with the approval are kept with it, so a resume that gives no flag has them. An action that finished is never run twice.

## Undo

[`fire undo`](/cli#fire-undo) takes back changes that needed an administrator the same way they were made: through the helper, behind the system's prompt again, from the record the helper wrote of what was there before. A setting of your own is put back as you. A run that waits for a restart has its resume removed.

A recipe can mark a change as one that is not undone, and the plan shows it before you approve: the Visual C++ runtime, for example, stays when a setup is undone, because other programs come to rely on it. Such a change is left as it is, the undo says so (`cannot be undone: undo record …`), the rest of the run is undone, and the undo succeeds: you agreed to it. A change that cannot be undone and that the plan did **not** show so before approval is left too, with everything else taken back — but the undo then says what it left (`not taken back: undo record …`) and exits 15 with the reason `UNDO_IRREVERSIBLE`, and `fire undo --json` lists it under `left`. See [`fire undo`](/cli#fire-undo).

Uninstalling Fire runs [`fire uninstall`](/cli#fire-uninstall) first. It takes back what Fire's setups did, as `fire undo --all` does, and reports how many changes the helper's ledger still lists as on the machine. Removing the helper is not its job: that is the installer's, or the package manager's. The one-line installer keeps the helper as long as its ledger lists a change still on the machine, because the ledger is the only record of how to undo it. See [Installing](/installing#uninstall).

## The helper's ledger

On Linux and macOS the helper looks for system tools only in `/usr/sbin`, `/usr/bin`, `/sbin` and `/bin`.
On Windows it gets system tools from the Windows system directory. For `winget` it looks in the machine's
App Installer package under `WindowsApps`. If it cannot verify that package's location and permissions,
the step stops. The helper never uses a `winget` alias in your profile.

The helper keeps its ledger outside your personal state root. Only the helper writes this folder.
Depending on system permissions, an administrator may need to inspect it.

| System | Folder |
|---|---|
| Windows | `%ProgramData%\Ever\Fire\helper` |
| Linux | `/var/lib/ever-fire/helper` |
| macOS | `/Library/Application Support/Ever Fire/helper` |

Fire reads the outcome of an administrator action from the ledger. If the helper ran but Fire cannot
read the ledger, the action may already have changed the machine. Fire reports the step as failed and
keeps its undo record for `fire undo`. If the ledger is unreadable during `fire uninstall`, Fire says
to keep the helper. An administrator can run `fire-helper --open` to check which changes remain.
