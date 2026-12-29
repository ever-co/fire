---
title: "State on disk"
description: "Ever Fire keeps everything it knows about a machine as files in one folder: where that folder is on each operating system, what is in it, and what undo and uninstall rely on."
sidebar_position: 11
---

Ever Fire has no database. Everything it knows about one machine is a file in one folder, the **state root**.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. The folder, its files, the lock and the file formats described here are built, and so are the runs, `fire undo` and `fire uninstall` that rely on them. Keeping secrets in the operating system's keychain is planned and not built: see [What is kept out of the files](#what-is-kept-out-of-the-files).

:::

## Where the state root is

| | Installed for one user (the default) | Installed for the whole machine |
|---|---|---|
| Windows | `%USERPROFILE%\.ever\fire` | `%ProgramData%\Ever\Fire` |
| Linux | `$XDG_DATA_HOME/ever-fire`, or `~/.local/share/ever-fire` | `/var/lib/ever-fire` |
| macOS | `~/Library/Application Support/Ever Fire` | `/Library/Application Support/Ever Fire` |

On Linux, `XDG_DATA_HOME` is used only when it holds an absolute path.

On Windows the root for the whole machine is made, and used, from a terminal that runs as an administrator: only SYSTEM and the Administrators group may open it. `fire state init --scope system` from any other terminal says so and exits 6, creating nothing (see [`fire state init`](/cli#fire-state-init)). Not yet tested on real hardware.

### Using another folder

Name the folder with the `--state-dir` flag or the `FIRE_STATE_DIR` environment variable. The flag wins. This is how to try Fire without touching the default folder:

```text
fire state init --state-dir ./try-fire
```

## What is in it today

`fire state init` creates `fire.json`, `config.json`, `admin.token`, `lock`, `ownership.jsonl`, `runs/` and `tmp/`. Every other file and folder is made by the feature that first needs it. A state root in use looks like this:

```text
<state root>/
  fire.json          what this install is: scope, version, channel, the machine's id
  config.json        settings, all with defaults
  admin.token        the token that guards the local API
  secrets.json       secrets Fire keeps, such as a sign-in's refresh token; owner-only
  lock               the single-writer lock
  ownership.jsonl    a list of everything Fire created or changed
  active.json        what is set up: which engine instance serves which model
  keys.json          the model endpoint's keys: each one's id, name and digest, never the key
  machine/           profile.json (the last probe saved), profiles/ (earlier ones), calibration.json, tuned.json
  kb/                the knowledge base: the releases kept, which one is in use, a search cache
  engines/           engines a setup unpacked
  envs/              the runtime environments an engine needs
  models/            the model files a setup placed
  store/             blobs/ (verified downloads, named by their SHA-256) and refs/ (what each one is);
                     folders/ (a model of several files, laid out under the names its engine expects:
                     each file a link to its download in blobs/, or a copy where the volume has no links)
                     and refs/folders/ (which model and build each folder is)
  downloads/         downloads not finished, or not yet verified
  bench/             results.jsonl: what benchmarks measured
  runs/<run_id>/     run.json, plan.json, journal.jsonl, undo.jsonl, logs/, backup/, tuning.json
  services/<id>/     one engine instance: service.json, pid.json or container.json, logs/
  jobs/<job_id>/     job.json and output: a job of a model that answers later
  update/            Fire's own updates: what a check found, each attempt, staged/ and previous/
  logs/serve.log     the log of the server the service starts
  telemetry/         how the machine is used, kept here and sent nowhere
  tmp/               scratch space
```

While a process holds the lock there is also `lock.json`, which names that process.

A machine attached to a controller ([Managed by a controller](/managed-mode)) has `attachment.json` — the controller, its labels and policy, and the SHA-256 of its token, never the token; its owner's alone — and `attachments.jsonl`, one line for every attach, change, rotation and detach, kept after a detach. Neither holds a token.

`admin.token` guards the [local API](/local-api): a request to it carries this token, or a session that the token's holder opened. In a run's folder, `logs/` holds each step's output, `backup/` a copy of every file a step replaced, and `tuning.json` what the run's tuning tried and kept. Under `update/`, `staged/` holds the programs an update downloaded and `previous/` the ones it replaced — see [Releases, updates and the service](/updates).

`config.json` holds the address the server listens on, where model files go, the goal and the brain you chose, what may be shared, how long telemetry is kept, how Fire updates itself, who may call the model endpoint without a key, and how risky steps and restarts are handled. A section left at its defaults may be absent.

Two things are kept outside the state root. The install manifest, `install.json`, describes Fire's program files and sits with them; only a desktop bundle that may not be written keeps it in the state root, as `update/install.json` — see [`fire install`](/updates#fire-install). The desktop app writes nothing in the state root — see [The desktop app](/desktop#what-it-writes-and-where).

On Linux and macOS, a state root that Fire creates can be read only by its owner, and so can `admin.token`. A state root for the whole machine is made its owner's alone (mode 700) before anything is written in it, and checked again once it is made: one that anyone else may use is refused with exit code 6. On Windows, a state root whose folder `fire state init` creates is given the access rules of your profile folder wherever it is — your account, SYSTEM and the Administrators group, nobody else — before anything is written in it; a folder that existed before keeps the rules it has. On a drive that keeps no access rules (not NTFS) nothing is set, and a recipe's run steps cannot be confined there (see [Engines kept off the network](/confinement#when-a-step-cannot-be-confined)).

Changes made as an administrator are recorded in the helper's own ledger, in a folder `helper/` under the state root for the whole machine — outside a state root for one user. See [Administrators and restarts](/approvals-and-restarts#the-helpers-ledger).

## One writer at a time

Only one process may write to a state root. It holds a lock that the operating system releases by itself if the process dies, so a crash never leaves the folder locked.

A second process is refused at once and is told which process holds the lock. Reading needs no lock.

You can see this with [`fire state hold`](/cli#fire-state-hold).

## How files are written

- **A settings or record file is replaced in one step.** The new content goes to a temporary file, is flushed to the disk, and takes the place of the old file. A reader sees the old file or the new one, never half of each.
- **A journal only grows.** Each entry is one line, flushed before Fire goes on. If a crash cuts the last line short, Fire removes that partial line the next time it opens the file and keeps every earlier entry.
- **Each file says which format version it uses.** Fire refuses to write to a state root made by a newer Fire, instead of guessing.

## What is kept out of the files

- **Secrets.** A secret Fire keeps — such as the refresh token of a sign-in to Ever — goes into `secrets.json`, a file in the state root with the same protection as `admin.token`. It is not encrypted; only that permission protects it. Keeping secrets in the operating system's keychain instead is designed and planned, not built; `secrets.json` then stays as the fallback for a machine with no keychain and for a state root for the whole machine. Before anything else is written, Fire removes what looks like a key, a bearer token or a password.
- **Your name and your machine's name, in journals.** The free text of journals and run records has your home folder replaced by `~` and the host name replaced by `<host>`.

Settings and the records that undo needs keep real paths, because they must work. They stay on your machine. See [Privacy](/privacy) for what leaves it.

## What undo and uninstall rely on

- **Every run keeps a plan and a journal** in its folder under `runs/`: what was decided, each step, and how it ended.
- **Every change gets an undo record before it happens:** what to do to reverse it, and what was there before. Undoing a run walks those records from the last to the first — [`fire undo`](/cli#fire-undo). A step that cannot be reversed is shown as such before you approve the plan.
- **Uninstall undoes every run first.** `fire uninstall` stops the service and removes its registration, undoes every run (`fire undo --all`), and says whether the helper may be removed: it is kept while its ledger lists a change still on the machine. The state root is kept. `fire uninstall --purge --yes` removes it, all but `models/` and `downloads/`; `--purge-models` removes those too. On Linux and macOS `--remove-program` also removes the programs. For an install for the whole machine, `fire uninstall` is not built yet. See [Installing](/installing#uninstall).

## Unpacking engine archives

The artifact record names the archive format. Fire reads `zip`, `tar.gz`, `tar.zst`, `tar.xz`
and a limited set of `7z` archives. For 7z, the data must use Copy, LZMA or LZMA2, optionally
with one x86 or ARM64 branch filter. Encrypted archives and links in 7z archives are refused.
You do not need to install an extraction program.

Fire writes into a temporary folder beside the destination. It checks the entry count,
the unpacked size and the file names, then records each file in `.fire-manifest.json`.
The folder appears at its destination only after those checks pass. If you see
[`UNPACK_REFUSED`](/reason-codes), keep the code and the entry number for the report.
The entry name stays out of the journal.

## The file formats

The formats are generated from the program's own types and published as JSON Schema files in the `schemas/` folder of the repository. A test fails when the two differ.

## Records that only grow

`bench/results.jsonl` holds what a benchmark measured on this machine: one line per record, added to and
never rewritten. Undoing a setup does not remove it — what was measured stays measured — and removing Fire's
state removes it with everything else. `fire setup` writes one record when it measures what it set up, and
one more for every setting its tuning tried. A record holds times and counts only: for a model of another
kind than text, the time of each answer to the microsecond, the length of the speech it answered with, and
the length of the recording it was sent as the knowledge base states it — never a word, a sound or a picture.
A run's `runs/<run_id>/tuning.json` is its own record of the tuning, replaced after every setting.
Where it is known how the engine drafted tokens, the record says the method and the file that drafted.
Each record also names the knowledge-base release it was made under and how that release was trusted: what
decides whether its row may be [shared](/privacy).

`telemetry/` is Fire's own record of how the machine is used, kept on the machine and sent nowhere:
`samples/<day>.jsonl` (one reading every ten seconds while `fire serve` runs, kept a day; a day's file stops at
64 MiB), `minutes/<day>.jsonl` (each minute's readings and the model endpoint's requests per model — counts and
times, never a request's text — kept 30 days) and `events/<day>.jsonl` (kept 30 days). The four windows are
settings of `config.json`'s `telemetry` section; a window of 0 keeps nothing of that kind.
`telemetry/shared/receipts.jsonl` is a copy of every byte [`fire share`](/cli#fire-share) sent, kept until you
clear it, and `telemetry/shared/state.json` what the sender remembers: when it last tried, when it tries again,
and which records it has handed over for good.

## Documents a setup replaces

Four documents are replaced whole by a setup, each as a change of the run with an undo record written first
and a copy of what was there kept in the run's folder: `machine/calibration.json`, what was measured on this
machine, in the form the next plan reads — each kind of model by its own figure, and what a model of
speech or images was seen to hold while it worked; `machine/tuned.json`, what a tuning kept, by this machine,
the engine's build, the model file and the settings it tried, so that the next setup with all of them the same
measures only what was kept instead of trying everything again; the record of an engine's instance,
`services/<id>/service.json`, when a tuning keeps another setting than the plan's; and `active.json`, what is set
up. `fire undo` puts back what each held, or removes it.

