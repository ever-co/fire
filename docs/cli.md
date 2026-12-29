---
title: "The fire command"
description: "What the fire command can do today: create and inspect the state root, describe this machine, sync and search the signed knowledge base, choose the setup brain, plan a setup, carry it out and undo it, make keys, share benchmark results, serve the local API, the model endpoint and Fire's page, stop the server, update Fire, install and uninstall it, and run its service. Flags, JSON output and exit codes."
sidebar_position: 9
---

`fire` is the command line of Ever Fire. Scripts and people drive Fire through it.

A build from source also makes `ever-fire`: the same program under its full name, which `ever fire` starts. Every
command on this page works the same under both names. The packages and installers place `fire`.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. This page describes exactly what the command does today: the foundations, reading this machine, the knowledge base and the hardware class it gives the machine, choosing and checking the setup brain, working out a plan and carrying it out — with changes that need an administrator and restarts when you allow them — undoing it, the keys of the model endpoint, sharing benchmark results, and serving the local API and the model endpoint, through which Fire's page sets the machine up and the dashboard changes it. Then Fire's own updates, its install and uninstall, the per-user service and stopping the server. So is [attaching the machine to a controller](/managed-mode). What runs on which system, and what has not been tested on real hardware, is on [Platforms](/platforms). Where the release host asks for a token, a command that fetches the knowledge base without one says which address refused it.

:::

## What exists today

| Command | What it does |
|---|---|
| `fire --version` | prints the version, the commit, the target and the build profile |
| `fire version` | the same; with `--json`, as a JSON document |
| `fire state` | shows where the state root is and what state it is in; never writes |
| `fire state init` | creates the state root; safe to repeat |
| `fire state hold` | a diagnostic: takes the single-writer lock and keeps it for a while |
| `fire probe` | describes this machine: hardware, operating system, and the model files already on it |
| `fire kb sync` | fetches a knowledge-base release, verifies it and unpacks it |
| `fire kb status` | shows which release is in use and what it holds; never writes |
| `fire kb class` | works out this machine's hardware class from the release's rules |
| `fire kb search <query>` | searches it the way the setup model does, inside the token budget |
| `fire kb show <article>` | prints one article |
| `fire kb verify` | re-checks the release on disk; fetches nothing |
| `fire brain list` | shows the brains the knowledge base offers, and which one is chosen |
| `fire brain test` | asks the chosen brain one question and checks that its answer validates |
| `fire brain set <kind>` | chooses which brain to use |
| `fire auth status` | shows whether this machine is signed in to Ever |
| `fire auth login` | signs in (needed only for the free hosted brain) |
| `fire auth logout` | signs out and removes the token from this machine |
| `fire plan --intent <intent>` | works out what Fire would set up on this machine and prints it; downloads, installs and starts nothing |
| `fire setup --intent <intent>` | makes the plan, asks you to approve it, and carries it out; carries an interrupted setup on |
| `fire undo` | takes back what a setup did; model files are kept unless you ask for them |
| `fire keys create\|list\|revoke` | makes, lists and revokes the keys that open the model endpoint |
| `fire share` | shows whether anonymous benchmark results are shared, previews the exact bytes, switches it, sends, lists receipts |
| `fire status` | shows what is set up, the service instances and whether each is running; never writes |
| `fire models load\|unload <model>` | loads or unloads a model that is set up, through the server that serves it |
| `fire models --untested` | lists the knowledge base's model candidates nobody here has run, as not yet tested |
| `fire attach`, `fire attachment`, `fire detach` | attaches this machine to a controller, shows the attachment and the policy in force, and ends it |
| `fire engines verify` | checks every file of each engine that is set up against the record made when it was unpacked or built; never writes |
| `fire serve` | serves the [local API](/local-api), the [model endpoint](/model-endpoint) and Fire's page — Setup and the [dashboard](/dashboard) — on this machine's loopback address |
| `fire open` | opens Fire's page on the running server in your browser, with a session of its own |
| `fire update [--check]` | checks for a new release of Fire, or applies it: run once, then swapped, the previous release kept |
| `fire install` | what the installers run: makes the program they placed an install, and registers the service |
| `fire uninstall` | takes back what Fire did — the service, every setup — and says what is left to remove |
| `fire stop` | asks the server of this state root to end in order, and waits until it has |
| `fire service install\|uninstall\|start\|stop\|restart\|status` | the per-user service that starts Fire's server when you sign in; with `--scope system`, the machine's service that starts it at boot |

`fire` with no command prints the help text.

## Flags every command accepts

| Flag | Environment variable | Meaning |
|---|---|---|
| `--state-dir <dir>` | `FIRE_STATE_DIR` | use this folder as the state root |
| `--scope user\|system` | `FIRE_SCOPE` | install scope; without it, the scope a state root named by `--state-dir` or `FIRE_STATE_DIR` was made with, otherwise `user` |
| `--json` | | print exactly one JSON document, for success and for failure |

The flag wins over the environment variable. See [State on disk](/state-on-disk) for where the state root is by default.

## fire --version

```text
$ fire --version
fire 0.3.0 (a1fcc0e2b3c4, x86_64-unknown-linux-gnu, release)
```

The line holds the version, the first twelve characters of the commit, the target the binary was built for, and the build profile. `fire version --json` adds the release channel and the versions of the file formats this binary reads and writes.

## fire state

Shows the state root; `fire state show` is the same. It reads and never creates anything, so it is safe on
any machine.

```text
$ fire state
state root:   /home/sam/.local/share/ever-fire (default)
scope:        user
exists:       no
initialised:  no
lock:         free
```

With `--json` the same facts are fields: `root`, `root_source` (`flag`, `env` or `default`), `scope`, `exists`, `initialised`, `layout_version`, `supported_layout_version`, `install` and `lock`.

A state root that does not exist yet is an answer, not an error: the command exits with code 0.

## fire state init

Creates the state root and the first files in it. Running it again changes nothing.

```text
$ fire state init --state-dir ./try-fire
created the state root
state root:   /home/sam/try-fire (flag)
scope:        user
exists:       yes
initialised:  yes (layout 1; this fire writes layout 1)
machine:      mch_01JD3W5N8Q0000000000000000
installed:    2026-11-13T10:00:00.000Z by fire 0.3.0 (edge)
lock:         free
```

**System scope on Windows** (`--scope system`) is made, and used, from a terminal that runs as an administrator ("Run as administrator"): the folder `%ProgramData%\Ever\Fire` is given an access list that lets SYSTEM and the Administrators group in and nobody else, and is checked once it is complete. From any other terminal the command exits 6, `permission_denied`, says so, and creates nothing — a root made there would be readable by every local user, and one made for you through a prompt would be one your own `fire` could not open. Every later command at system scope runs from such a terminal too. Not yet tested on real hardware: the tests run it over a stand-in for the access list.

**Every command checks a system root before it reads or writes in it.** On Linux and macOS the folder must be its owner's alone (mode `0700`, not a link) and owned by root or by you; on Windows its access list must let in nobody but SYSTEM and the Administrators group, and it must be theirs, like Fire's folders above it. A root that fails is refused with exit 6, `ACCESS_TOO_WIDE`, before anything is read: the machine's service runs as root or SYSTEM and would otherwise trust files someone else may change.

## fire state hold

A diagnostic. It takes the single-writer lock, says so, keeps it for `--seconds` (30 by default, at most 3600) and lets go. It exists so the lock can be seen working from two terminals.

```text
# terminal 1
$ fire state hold --state-dir ./try-fire --seconds 60
holding the lock of /home/sam/try-fire as process 4242 for 60 s (diagnostic)

# terminal 2
$ fire state hold --state-dir ./try-fire
fire: the state root is locked by process 4242
$ echo $?
4
```

Only one process may write to a state root at a time. A second one is refused at once and is told who holds the lock.

## fire probe

Describes this machine. It reads and never changes anything, needs no administrator rights, and makes no
network request. [What the probe reads](/machine-probe) is the field-by-field list, including what it never
reads.

```text
$ fire probe
machine:   windows 11 (build 26100) x86_64, laptop, on mains power
processor: 13th Gen Intel(R) Core(TM) i7-1360P — 4 performance + 8 efficiency cores, 16 logical, avx2 avx_vnni
memory:    31.7 GiB total, 4.1 GiB available, lpddr5 6000 MT/s — 96.0 GB/s theoretical
graphics:  gpu:pci:0000:01:00.0 nvidia NVIDIA GeForce RTX 3050 — 4.0 GiB total, driver 537.13
storage:   C:\ NTFS — 58.5 GiB free of 453.7 GiB, ssd (system, state_root, temp)
models:    4 store(s) scanned, 0 model file(s) found; 0 engine(s) installed
unknown:   69 fact(s) could not be read (--json for the list)
warnings:  HYPERVISOR_PRESENT, DISPLAY_ADAPTER_IGNORED
hash:      2e3160167e17d2e324501ec851594ec1a61c8fd502ff63432c2e69bd98150fcf
```

Nothing in that output is a verdict: the probe reports facts, and the [knowledge base](/knowledge-base) is
what decides what they mean.

| Flag | What it does |
|---|---|
| `--fast` | facts only, no measurement. The default; well under a second |
| `--full` | adds the quick measurements: memory bandwidth, disk read, graphics memory budget. About fifteen seconds |
| `--json` | print the whole document instead of the summary |
| `--out <file>` | also write the document to a file |
| `--save` | also write it into the state root, keeping the last twenty captures |
| `--gpu-allocation <PERCENT>` | with `--full`: also prove each graphics card's memory by allocating up to that share of it (1 to 100) for about a second. Fire says what it will do and asks first; a program using a card may fail meanwhile. Off unless given |
| `--yes` | answer yes to that question, for a run with no terminal |

`--gpu-allocation` without `--full` is a usage error, and so is `--gpu-allocation` with no terminal to ask on
and no `--yes` — refused before anything is read. At the question, anything but `y` or `yes` probes without the
test.

`--fast` and `--full` together is a usage error (exit code 2). `--save` needs an initialised state root (exit
code 3 when there is none) and takes the single-writer lock (exit code 4 when another process holds it).

A probe that could not read some facts still exits **0**: unknown facts are the normal case, and each one is
listed in the document with the reason it is missing.

```text
$ fire probe --json | jq '.unknown[0], .memory.total_bytes, .memory.sources.total_bytes'
{ "fact": "memory.kind", "reason": "needs_admin" }
34027192320
{ "source": "firmware", "confidence": "high" }
```

## fire kb

Everything Fire knows comes from a signed [knowledge base](/knowledge-base). These commands fetch it, check it and look inside it. Only `sync` writes anything.

### fire kb sync

```text
$ fire kb sync --kb-source ./kb-out --kb-keys ./kb-keys
verified and unpacked knowledge base edge release 7
source:       the compiled bundle in ./kb-out
signed by:    dev (development keys)
compiled:     2026-11-12T09:00:00Z
expires:      2026-11-26T09:00:00Z
posture:      fresh
```

| Flag | Meaning |
|---|---|
| `--channel stable\|beta\|edge` | which channel to sync; the default is the channel this build of Fire follows |
| `--kb-source <dir>` | read a bundle from a folder instead of the network: the output of the knowledge base's own compiler, or an already unpacked release |
| `--kb-keys <dir>` | development only, and only with `--kb-source`: verify against the public keys in this folder instead of the ones built into Fire |
| `--candidates [folders]` | also fetch the release's **model candidates**: models the knowledge base found on the model hub and nobody here has run. They are an archive beside the release, checked against its signed manifest before it is opened, and kept beside the release. Nothing else fetches them. The candidates that are folders (safetensors and MLX repositories) are an archive of their own, fetched only with `--candidates folders`: no engine of a release serves one yet, and a plan that names one says so. `fire kb status` gives the two apart |

A bundle read from a folder gets **exactly** the same checks as one from the network — the signature, the expiry, the hashes, all of it. The override skips the network, not the trust.

`--kb-keys` exists so that someone who compiled and signed a bundle themselves can test it: they do not hold the key that is built into Fire. A release accepted that way is marked `development` everywhere it is shown, and it never raises the release number this machine will accept in future.

:::note[When a sync is unavailable]

Fire holds one key for `edge` and two each for `beta` and `stable`. Check the [published bundles](https://github.com/ever-co/fire-kb/releases) for your channel. If the server has no release for that channel, sync reports "unavailable" and exits with code 22. A build without a trusted key for its channel returns the same code with `NO_TRUSTED_KEYS` before contacting the server.

`fire kb sync` without `--kb-source` fetches over the network. Where the release host asks for a token and the machine holds none, the server refuses the fetch and the command exits with code 22. `--kb-source` is the way to work without one.

:::

### fire kb status

```text
$ fire kb status
knowledge base: edge release 7 (schema major 1)
posture:        fresh (system-level steps allowed)
signed by:      dev (development keys)
compiled:       2026-11-12T09:00:00Z from ever-co/fire-kb@0123456789ab
expires:        2026-11-26T09:00:00Z
trusted keys:   dev:405932B47B907F16
holds:          10 articles, 3 artifacts, 3 recipes, 1 classes, 1 services
```

With a release whose model candidates were synced, a line says how many there are, when they were read from the hub, whether they are on this machine, and how many were named here; a release that has none prints no such line.

The **posture** is one of four:

| Posture | Meaning |
|---|---|
| `fresh` | a release is in use and has not expired |
| `stale` | it has not expired, but the last sync attempt failed |
| `expired` | it has passed its expiry; Fire keeps serving it, warns, and holds back **new** steps that need administrator rights |
| `none` | nothing has ever been synced |

A **test build** of the knowledge base — its own test models laid over the catalogue, made by `kb compile --test`
for testing Fire — is read as any release, and only with `--kb-keys`, because no released key signs one. The
status names it in a line of its own, after `signed by:`, so that one in use by mistake is seen:

```text
test build:     yes — the knowledge base's test models laid over its catalogue (`kb compile --test`), for testing Fire and never for a machine in use
```

### fire kb class

What the knowledge base makes of this machine. It probes the machine, applies the release's `classes/rules.yaml`, and prints the answer with the rule that produced each part of it.

```text
$ fire kb class
hardware class: cpu.s
family:         cpu
tier:           s
best device:    cpu (no rule claimed a graphics card)
usable memory:  11.16 GiB (11980124160 bytes) (by the `cpu` rule)
tags:           hypervisor-host, wsl2-available
derived by:     release 25, rules_version 2, from a fast probe
```

The class is `family.tier`. The **family** says which software stack applies, the **tier** says how large a model fits, and the **tags** carry everything situational. All of it comes out of the knowledge base: Fire holds no boundary, no family name and no idea of which graphics card is better than which. That is why the release number and `rules_version` are on the last line — the same machine is a different class under a different rule set, and two answers can only be compared if you know which rules produced each.

**Best device** is the line to read first when a class looks wrong. The rules are tried against each graphics card in turn, and the one that is chosen decides almost everything below it; where no rule claims a card, the machine runs on its processor and says so.

**Usable memory** is measured now, not nominally: it moves with whatever else is open, so a machine with a browser running is tiered lower than the same machine after it closes. Run it twice and the figure will differ.

Any warning the rules raise is printed under the answer rather than swallowed — a fact a rule needed and this machine does not report, a release with no rules at all. A class with a warning behind it is a class to distrust.

| Flag | Meaning |
|---|---|
| `--profile <file>` | use a document `fire probe --out` wrote instead of probing again, so a class can be re-derived later or from another machine |
| `--full` | take the quick measurements first, as `fire probe --full` does. Slower, and it changes nothing unless a rule reads a measured fact |
| `--json` | print the answer as one JSON document |

It needs a synced release. With none, it exits with code 20, `kb_not_synced` — the same code as every other `fire kb` read, not one of its own.

The class lives here and not as a flag on `fire probe` because the answer is the knowledge base's, not the probe's. `fire probe` reports facts and makes no judgement about them, and it works with no knowledge base at all; that is worth keeping.

### fire kb search

The same snippets the setup model would be given: at most about 900 tokens in at most three, each labelled with the article it came from, and a section that does not fit is left out whole rather than cut in half.

```text
$ fire kb search "reinstall the engine"
3 snippet(s), 39 of 900 tokens, from release 7

[fix.example-problem] Example failure — brief (19 tokens)
A synthetic failure of the example engine and the reinstall that fixes it.
```

`--budget <tokens>` changes the budget.

### fire kb show

```text
$ fire kb show engine.example
engine.example — Example engine
type engine, status active, from engines/example/article.md
…
```

### fire kb verify

Re-checks the release on disk against the signature and the hashes. It fetches nothing, so it works offline and on a release whose files have been disturbed.

```text
$ fire kb verify
release 7 on edge verifies: 16 file(s), signed by dev (development keys)
```
## fire brain

Which model helps with setup, and whether it works. See [The brain](/brains) for what each kind sends and where.

```text
$ fire brain list
knowledge base: release 23 of the knowledge base
chosen:         no model: the knowledge base's defaults

brain.ever-api — Ever API brain
  kind:     cloud   licence: Ever API service terms (commercial use allowed)
  needs:    network.online is true (not checked yet)
  limits:   Hosted by Ever behind a sign-in, with a per-account and per-device budget. …
  checked:  no evaluation record listed

brain.qwen3-5-4b — Qwen3.5 4B on this machine
  kind:     local   licence: Apache-2.0 (commercial use allowed)
  needs:    memory.total_bytes at least 8589934592 and cpu.cores.logical at least 4 and storage[state_root].free_bytes at least 4294967296 (met)
  limits:   A 2.74 GB download before the first decision, then processor time for every call. …
  checked:  no evaluation record listed
```

The brains come from the knowledge-base release that `fire kb sync` accepted. With nothing synced yet the command exits with code 20; `--kb-source <dir>` reads a release's `index/` folder instead, for working on the knowledge base itself.

The `checked` line reports whether the catalogue lists an evaluation record. In JSON this
is the `evaluated` flag. A record can describe an older set of inputs. The knowledge base
release gate checks the scores and whether those inputs still match.

Each brain states what a machine needs to run it, and the command checks that against this machine with a fast, read-only probe. After each condition it says one of three things:

| It says | It means |
|---|---|
| `met` | this machine meets every part of the condition |
| `not met` | at least one part fails, whatever the rest say |
| `not checked yet` | the machine could not answer one of the facts, so Fire does not guess |

When this machine is below what a brain needs, the list ends by naming those brains and the ones that remain:

```text
this machine is below what these need: brain.qwen3-5-4b
the ones that remain: brain.ever-api, brain.minicpm5-2b, brain.own-key; or no model at all, which takes the knowledge base's defaults
```

With `--json` the same brains are listed under `below_minimum`, which is absent when there are none.

`fire brain test` asks one constrained question and checks the answer the way every real answer is checked. The brain with no model needs nothing at all:

```text
$ fire brain test --brain none
brain:   none
leaves this machine: no
answer:  {"action":"propose_slot","candidate":"check.first","slot":"check","why":"the highest-ranked candidate, chosen without a model"}
check:   passed (the answer validated)
```

Add `--show-sent` to print exactly what would be sent to the brain. With `--answer <JSON>` the command checks an answer you supply against the same rules, without calling anything — which is how you can see a refusal for yourself:

```text
$ fire brain test --answer '{"action":"install","what":"everything"}'
fire: the answer was refused: unknown_action at `action` (nothing changed; the brain selects, Fire acts)
$ echo $?
31
```

`chosen` is the brain you chose. Until you choose one, it says nothing is chosen yet, and Fire plans with no model (the knowledge base's defaults) until you do; `--json` then has no `selected`.

`fire brain set <local|ever|byok|none>` stores the choice in the settings. For a local brain, `--brain-id <id>` names which one, by the id `fire brain list` shows (`brain.qwen3-5-4b`, say). For your own key it also takes `--provider`, `--model`, `--base-url` and `--key-file <file>`; it stores the **name** the key is kept under, never the key. `--key-file` reads the key from a file once — the form a [controller](/managed-mode) hands one over in — into the secret store, under `brain.key.<provider>` (`brain.key.compatible` when no provider is named), and leaves the file as it is. `--base-url` is `https`, or `http` to this machine's loopback address only (`127.0.0.1`, `::1`, `localhost`); anything else exits 2.

## fire auth

Signing in to Ever, which is needed only for the free hosted brain. The local and `none` brains never ask for an account.

```text
$ fire auth login
To sign in, open https://auth.ever.co/device and enter the code WDJB-MJHT
Waiting for the sign-in to finish...
fire: signed in to Ever ID at https://auth.ever.co as you@example.com (account 402799682364901856); the session is kept on this machine
$ fire auth status
issuer:     https://auth.ever.co
provider:   Ever ID (ever-id)
client:     <Fire's client id at Ever ID>
signed in:  yes
account:    402799682364901856
scope:      openid email offline_access
expires:    2026-12-08T22:41:07Z
token kept: in the file store
device key: yes
```

`fire auth login` shows a short code and the address to type it at, then waits until you have finished in the browser (or the code expires). `--browser` opens the sign-in page itself instead and waits for it to come back to Fire on this machine; if no browser opens, Fire prints the address. The code is printed by Fire, on standard error, and written nowhere else. When the sign-in is done Fire asks Ever ID whose account it is, prints your e-mail address once and keeps only the account's identifier. `fire auth logout` revokes the token and removes it and the device key from this machine — and removes them even if the revocation call fails, telling you that it did.

Fire keeps the **refresh token** on this machine (in the secret store) and never writes the access token down, which is why it asks Ever ID for `offline_access`: a later `fire` command renews its access from the kept refresh token.

Fire signs in with **Ever ID**, the account service at `auth.ever.co`, unless you pick Rauthy instead. Three environment variables choose where, and none of them is a secret — Fire is a public client and holds no client secret for either:

| Environment variable | Takes | Without it |
|---|---|---|
| `FIRE_AUTH_PROVIDER` | `ever-id` or `rauthy` (any case; `ever_id` works too) | `ever-id` |
| `FIRE_AUTH_ISSUER` | the provider's address, `https` (or `http` on this machine only) | `https://auth.ever.co`, for both |
| `FIRE_AUTH_CLIENT_ID` | Fire's client id at that provider | Fire's own client at `auth.ever.co` and at `auth-stage.ever.co`; `ever-fire` for Rauthy |

An empty value counts as unset. Any other provider name, an address that is not `https`, or a client id with a space in it makes every `fire auth` command exit 2 and say which variable is wrong. At an issuer Fire has no client for, `fire auth login` exits 2 and names both ways on — `FIRE_AUTH_CLIENT_ID=<client id>`, or `FIRE_AUTH_PROVIDER=rauthy` — while `fire auth status` and `fire auth logout` work as usual. Fire asks Ever ID for `openid email offline_access` and Rauthy for `fire:setup`, and refuses a token that comes back with more. To sign in to Ever ID's stage instance, set `FIRE_AUTH_ISSUER=https://auth-stage.ever.co`.

A machine keeps one sign-in, and remembers where it was made. A sign-in made with one provider (or one client id) is never sent to the other: after you switch, `fire auth status` says `signed in: no` and names where the kept one came from on an `elsewhere:` line (`other_session` in `--json`), and the hosted brain asks you to sign in again. Signing in again replaces it; `fire auth logout` removes it without sending it anywhere.

When the sign-in service cannot be reached, `fire auth login` exits with code 30 and keeps nothing. `fire signin` and `fire signout` work as aliases.

## fire plan

What Fire would set up on this machine for what you ask of it — and nothing else. It reads the synced knowledge base, measures the machine, ranks every model the catalog holds for it, lets the chosen brain pick among the ones that fit, checks the result, and prints the plan. **Nothing is downloaded, installed or started.** The only thing that appears on disk is one folder under `runs/` in the state root, with the three files that say how the plan was arrived at.

```text
$ fire plan --intent balanced
plan for:       cpu.s · intent balanced
knowledge base: release 43
brain:          none: the knowledge base's defaults; 2 calls

text
  engine:       engine.llama-cpp
  model:        model.qwen3-5-4b
  file:         qwen3-5-4b.gguf.q4-k-m (quantisation Q4_K_M, 5.21 bits per weight, 2.55 GiB)
  context:      32768 tokens (the model's own limit is 262144), full placement
  memory:       3.60 GiB planned on ram of 7.70 GiB usable, 4.00 GiB kept free, 0.10 GiB to spare; nothing is planned for the engine's working buffers, which this release gives no size for, so they come out of what is spare and kept free
  speed:        about 0.7 tokens/s, with no range known, evidence: prior; on ram: an estimate from a first proposal, not yet measured on any machine like this one (`prior.ram-cpu.fraction`)
  chosen by:    the knowledge base's default: the highest-ranked candidate, chosen without a model
  ranked 1:     Ranked 1 of 5 for `balanced`: fits whole in main memory at a context of 32768 tokens with 0.10 GiB to spare; …
  note:         PRIOR_IS_A_PROPOSAL: The speed in main memory rests on `prior.ram-cpu.fraction`, which is a proposal: 0 measured rows stand behind it. …
  note:         QUALITY_UNKNOWN: No task was named, so the quality of `model.qwen3-5-4b` was not judged.
  other candidates (4; pick one with --model):
    2. model.qwen3-5-2b · Q4_K_M · 1.6 to 1.6 tokens/s (prior) · context 196608 · 1.19 GiB
    …
  kept out (27):
    model.gemma-4-12b · Q8_0
      DOES_NOT_FIT: At a context of 32768 tokens `model.gemma-4-12b` needs 12.61 GiB …, and main memory allows 3.70 GiB …: it is short by 8.91 GiB.
      speed: not estimated
    …

downloads:
  qwen3-5-4b.gguf.q4-k-m · 2.55 GiB · licence Apache-2.0 · from huggingface.co · a large download, which asks for consent
  llama-server-sidecar.b12287.win-x64.cpu · 0.02 GiB · licence MIT · from github.com
steps:
  1. engine.llama-cpp/install (variant windows-x64-cpu) · class S1 · undo: auto
  2. store/model · class S1 · undo: kept · consent: large_download
  3. engine.llama-cpp/serve (variant windows-x64-cpu) · class S1 · undo: auto
  4. engine.llama-cpp/verify (variant windows-x64-cpu) · class S0 · undo: none
actions:
  1. fetch llama-server-sidecar.b12287.win-x64.cpu (0.02 GiB) — engine.llama-cpp/install#get-engine · class S1 · undo: auto
  2. unpack engines/llama-cpp/b12287 — engine.llama-cpp/install#unpack-engine · class S1 · undo: auto
  3. run engines/llama-cpp/b12287/llama-server.exe with 1 argument, confined network: none, writes: low_integrity (NETWORK_NOT_ON_THIS_SYSTEM, LOW_FOLDERS) — engine.llama-cpp/install#version · class S1 · undo: none
  4. run engines/llama-cpp/b12287/llama-server.exe with 1 argument, confined network: none, writes: low_integrity (NETWORK_NOT_ON_THIS_SYSTEM, LOW_FOLDERS) — engine.llama-cpp/install#loads · class S1 · undo: none
  5. fetch qwen3-5-4b.gguf.q4-k-m (2.55 GiB) — store/model · class S1 · undo: kept · consent: large_download
  6. service llama-server — engine.llama-cpp/serve#register · class S1 · undo: auto
  7. service engines/llama-cpp/b12287/llama-server.exe with 22 arguments, confined network: none, writes: none (NOT_ASKED, NETWORK_NOT_STATED), llama-server — engine.llama-cpp/serve#start · class S1 · undo: auto
  8. http_check llama-server — engine.llama-cpp/serve#healthy · class S0 · undo: none
  9. http_check llama-server — engine.llama-cpp/serve#generates · class S0 · undo: none
  10. http_check llama-server — engine.llama-cpp/verify#context-applied · class S0 · undo: none
  11. http_check llama-server — engine.llama-cpp/verify#sequences-applied · class S0 · undo: none
  12. http_check llama-server — engine.llama-cpp/verify#name-applied · class S0 · undo: none
  13. http_check llama-server — engine.llama-cpp/verify#generates · class S0 · undo: none
actions digest: sha256 5b334a95b5ed747f47332691934f090c3c7ac3b5af063ebbce989b01e3169bb7
totals:         2.58 GiB to download · 0 actions that need administrator rights
notes:
  time_not_estimated: The time the plan would take and the restarts it would need are not estimated yet.
run:            runs/run_01M7D9KZ52FZ88K2WM7JC6CYE6 (run.json, plan.json, review.json, journal.jsonl). Nothing was downloaded, installed or started, and nothing else was written.
```

That is a real plan for a small processor-only machine; yours will differ, and so will this one as the knowledge base learns more. How to read it:

- **Every number is the estimator's or the catalog's**, and each says what it rests on. A **speed** is always its two ends, its evidence level and the row of the knowledge base's prior table behind it. Where that row is a first proposal with no measurement behind it, the line says exactly that; where the table states no range, the line shows one figure and says no range is known rather than dressing one number up as two. Fire prints no speed it cannot stand behind: a candidate it could not estimate says "not estimated" and why.
- **Memory** is what the plan takes, what the machine's class allows, the margin kept free, and what is left over. A plan can fill its budget almost exactly; where the knowledge base gives no size for an engine's working buffers, the line says that they come out of that remainder, so a tight plan does not read as a comfortable one.
- **Downloads** say what the knowledge base states about each file, and say "not known" where it states nothing: whether a licence has to be accepted first, and whether the host asks for an account. Fire never reads a missing statement as "no".
- **Chosen by** says who decided: the brain, you (with `--model`), or the knowledge base's default — the highest-ranked candidate that passes every check, which is also what you get with no brain at all. The brain only ever picks among candidates Fire has already ranked and checked; its answer is validated against that list, and an answer naming anything else changes nothing.
- **Other candidates** are the ones that also fit, in rank order. **Kept out** lists every other model of the catalog with the reason, so nothing is dropped in silence.
- **Actions** are what a setup would carry out, in order, and nothing else: each recipe of the chosen engine resolved for this machine and this model, with the model's own download between the engine's install and what serves it. Every line says what kind of action it is, what it is about — the file it fetches, the folder it unpacks into, the program it starts, with how many arguments and how this system will confine it (what keeps it off the network and its writes in place, with the codes of what it cannot), the service it acts on — the step of the recipe it comes from, its safety class, how it is undone, and the consent it needs. The **digest** under the list is recorded in `plan.json`: a setup carries out the list with that digest and no other. A plan made by an earlier build lists no actions and says so.
- **A model of several files** — one an engine is handed as a folder — is fetched file by file, each a `store/model` action with a line of its own under `downloads`, and then laid out as one folder in Fire's store by a `store/model_folder` action, which downloads nothing: each file of the folder is a link to its verified download, or a copy where the disk has no links. An undo removes the folder and keeps the files, as it keeps any model; `fire undo --models` removes those too.
- **Steps** come from the recipes the knowledge base carries for the chosen engine, each with its safety class and how it is undone. A release with no recipe for the engine lists none and says so: the plan can be read, and could not be carried out yet.

| Flag | Meaning |
|---|---|
| `--intent <intent>` | what matters most: `fastest`, `faster`, `balanced`, `smarter` or `smartest`. Needed. Moving it ranks the catalog again: a larger working context, a speed floor, other weights |
| `--model [<slot>=]<id>` | pick this model instead of the one Fire would choose: `<slot>=<id>` for a slot (`embeddings=…`, `stt=…`), a plain `<id>` for the text slot; repeat the flag once per slot, for slots the run plans (`--slots`). A model of another slot, a slot named twice and a slot not planned are refused (exit 2). For the text slot: A model's id, or a hub repository written `owner/name` — `owner/name:<label>` for one build — looked up as a curated model's repository first, then as one of the release's model candidates, by its own name or by the one it says it was made from. A candidate is shown as **not yet tested**, with its licence as the knowledge base states it, and a setup of it asks for the consent `untested_model`; it is never chosen unless named. A name in neither is refused (exit 2), and nothing is looked for on the hub. The candidates must have been synced (`fire kb sync --candidates`); otherwise the command says so (exit 20, `CANDIDATES_NOT_FETCHED`). The pick is checked like any other choice: if it fits it becomes the plan (the earlier plan is kept beside it); if it does not, the plan stays as it was, the output says why, with the model's memory plan and estimate as far as they could be worked out, and the command exits with code 11, `pick_refused` |
| `--brain <kind>` | plan with this kind of brain instead of the chosen one. `none` needs nothing else |
| `--workload <name>` | what the model will be used for, by the name the synced knowledge base gives it (`chat`, `coding`, `agent` today; without it, `chat`). It sets the floor every goal keeps (`coding` and `agent`: a 64 Ki-token window shared by two conversations, and tool calling) and the task Smartest judges quality on. The plan's first lines name it. A name the release does not define is refused with the ones it does (exit 2), before anything is written |
| `--device <id>` | plan on this device of the machine instead of the knowledge base's best one, by the id [`fire probe`](#fire-probe) gives it: a card's `gpu:…`, or `cpu` for the processor. The class, the memory a model may use, the build and the card the engine is told to use are worked out for it, and the plan's first line names it. An id the machine does not have, or a card the knowledge base counts as none a model runs on, is refused with the devices it has (exit 2), before anything is written. See [Platforms](/platforms#a-machine-with-more-than-one-card) |
| `--untested` | also list the model candidates named on this machine, after every curated model and marked not yet tested. It chooses none of them: only `--model` does |
| `--licence-use <class>,…` | switch on, for this run only, a licence class that the knowledge base keeps off by default, by its word (`non-commercial`, `research-only` today): each is a statement of what this use is, which only you can make. It adds to an operator's policy and never takes away, and the run keeps it in its record. A word that is no such class of the release is refused with the ones that are (exit 2) |
| `--slots <slot>,…` | the slots to plan, by the knowledge base's words — `text`, `embeddings`, `rerank`, `stt` (speech to text), `tts` (text to speech), `image`, `video`, `realtime` — separated by commas, each once. Without it, `text`. A word that is no slot, or one named twice, is refused (exit 2). See [Several slots](#several-slots) below |
| `--max-class <S2\|S3\|S4>` | plan as if this class were granted, to see what a grant to [`fire setup`](#fire-setup) would select. Without it, `S2`: nothing that needs an administrator or a restart. See [Administrators and restarts](/approvals-and-restarts) |
| `--profile <file>` | plan for a machine profile `fire probe --out` wrote instead of this machine |
| `--fast` | skip the quick measurements. About ten seconds faster; a machine whose speed estimate rests on a measured figure then gets none, and the plan says so |
| `--json` | print the plan as one JSON document: everything above, with every candidate and every reason |

**When nothing meets the intent.** An intent can ask for more than a machine can give — a speed floor above what it can do, a context nothing fits at. Fire then says so plainly: which reasons kept how many candidates out, with the figures, and which is the nearest intent that does have a candidate here. It does **not** plan for that other intent in your place. The plan is printed with the slot undecided and the command exits with code 10, `plan_incomplete`, so a script cannot take it for a plan:

```text
$ fire plan --intent smartest
…
Nothing meets the intent `smartest` for the text slot on this machine. 26 of 32 candidates: DOES_NOT_FIT. 6 of 32 candidates: BELOW_SPEED_FLOOR. For example: At a context of 32768 tokens `model.gemma-4-12b` needs 12.61 GiB …: it is short by 8.63 GiB. The nearest intent with a candidate here is `balanced`. Fire did not plan for it in your place.

To plan the text slot for it: `fire plan --intent balanced`.
```

**When the engine has no recipe for this machine.** A release can carry an engine's recipes for some systems and not for others. On a machine none of them applies to, every choice that needs that engine is refused, the line says which recipe and why (`VARIANT_NONE`, with the build that came nearest and the first condition it misses), the plan is incomplete and the command exits 10. The ranking is still printed in full: what would fit is not hidden because it cannot be set up yet. Which build each system gets, and what it needs, is on [Platforms](/platforms).

**On a machine with more than one card.** The plan is for one card, the best one by the knowledge base's rules, and the action that starts the engine names it and how the engine is told to use it — for example `on gpu:… as CUDA_VISIBLE_DEVICES (uuid, read again at every start)`. When the engine's definition gives no way to name one card for the chosen build, that build is not offered (`DEVICE_NOT_SELECTABLE`), the plan is incomplete and the command exits 10: the engine would otherwise spread over every card while the plan counted one. See [Platforms](/platforms#a-machine-with-more-than-one-card).

**A brain that cannot be reached never stops a plan.** If the chosen brain is not running, is rate-limited or refuses the credentials, the plan is made from the knowledge base's defaults and the first lines say so. Nothing is started to make a brain available.

It needs a state root and a synced release: with no state root it exits 3, with no release 20 (`kb_not_synced`), and in both cases writes nothing. On a build that holds no key for its channel `fire kb sync` cannot fetch a release, and the answer says so instead of sending you to it, with the reason `NO_TRUSTED_KEYS`. The measurements write one temporary file into the state root's own `tmp/` folder and remove it again.

<a id="several-slots"></a>**Several slots.** `--slots text,embeddings,stt` plans each slot named, on one machine, so that what they hold together fits. The knowledge base's residency policy says which of them stay loaded and which are loaded when a request asks for them, by how much memory the machine has; the plan's first lines and each slot say which. The slots that stay loaded are planned first, then the ones loaded on demand, and text last: text takes whatever room it is given, so it is planned in what the others leave, keeping room for the largest on-demand one beside it. Each slot shows its own figure in its own unit — tokens per second for embeddings and reranking, seconds of work per second of audio for speech, seconds per image or clip — with what it rests on. Under `devices`, the plan says per device what the resident slots hold, the largest on-demand slot beside them and what is left. A slot the release offers no model for is left without a choice and the others are planned; the plan is then incomplete (exit 10) and says which. An engine two slots share is installed once, and each slot gets its own instance of it.

Each run leaves its folder under `runs/`: `run.json` (what was asked), `journal.jsonl` (every stage, every question put to the brain and what was done with the answer), `plan.json` (the plan, unapproved — [`fire setup`](#fire-setup) is what approves one) and `review.json` (the review: the document `--json` prints, kept so that the [local API](/local-api) and anything that reads the run shows the same one).

## fire setup

Sets this machine up. It makes the plan [`fire plan`](#fire-plan) makes, asks you to approve it, and carries it out: the engine's archive fetched, checked against the size and SHA-256 the release pins, and unpacked; the release's own checks of the program run; the model fetched and checked the same way; the engine registered and started on a loopback port; the release's checks asked of it. Then it writes `active.json`, which names what is set up, and the run is `DONE`.

**Measuring.** In `BENCH` the run measures the engine it started, with the knowledge base's benchmark profile for the slot: the profile's requests go through the run's own model endpoint as any program's would, the machine's load is sampled over the same window, and one record is added to `bench/results.jsonl` in the state root — the time to the first token, the prompt and generation speeds, the engine's own token counts, whether the machine was quiet enough for the profile, and the row the knowledge base's results are made of, with this machine described in its words (or why no row could be stated). That file only grows: an undo does not take a measurement back. A slot the knowledge base has no profile for is not measured, and the run says so. Each record also says what the plan expected of it.

**Calibrating.** Right after the record, what it measured is added to `machine/calibration.json` — how much faster or slower the engine was than the plan's estimate, and what it held in memory beyond its plan — when the machine met what the profile requires of it. The file is replaced as a change of the run, with what was there kept for `fire undo`; the run's lines say what was observed, and why not when nothing was. The next `fire plan` for this machine shows the calibrated speed. Its speed line says `evidence: calibrated` and that the prior was corrected by what was measured on this machine; a note says by how much.

**Tuning.** In `TUNE` the run tries the settings of the engine's tuning guide that its recipe can start it with, one at a time and inside the time the knowledge base states: each is a start of the engine with that setting, the engine's own proof, and the benchmark again, its record added. A setting is kept only if it measured faster than the plan's own on a machine that met the profile's requirement. Every setting tried is a line, and the run's `tuning.json` holds them all. The setting kept is written into the engine's record — a change of the run, which `fire undo` takes back — and the engine is started with it before the checks of `VERIFY` are asked of it; `active.json` names it under `knobs`. When the knowledge base states no time, or nothing can be tried on this machine, the run says so and the engine is left as the plan started it.

| Flag | Meaning |
|---|---|
| `--intent <intent>` | what the plan is for; needed to make a plan, not needed to carry an interrupted setup on |
| `--model <model>`, `--brain <kind>`, `--fast`, `--untested`, `--licence-use <class>,…` | as [`fire plan`](#fire-plan) takes them |
| `--workload <name>` | what the model will be used for, as [`fire plan`](#fire-plan) takes it; a setup that is carried on keeps the one it started with, so it cannot be given with `--resume` |
| `--device <id>` | plan on this device instead of the knowledge base's best one, as [`fire plan`](#fire-plan) takes it; a setup that is carried on keeps the one it started with, so it cannot be given with `--resume` |
| `--slots <slot>,…` | the slots to plan, as [`fire plan`](#fire-plan) takes them; without it, `text`. A setup that is carried on keeps the ones it started with |
| `--yes` | approve the plan without being asked |
| `--headless` | ask nothing on a terminal, even when one is attached: the plan is approved by the policy in force or not at all (exit 16), and a restart is the policy's to make or waits (exit 12). It grants nothing |
| `--idempotency-key <key>` | name this request with a key of 16 to 64 characters of `A-Z a-z 0-9 _ -`: the run made with it is carried on, or — once it has ended — printed with its outcome's code, instead of starting another; the same key with another request exits 47 `IDEMPOTENCY_KEY_REUSED`. The same key as `POST /fire/v1/runs` takes, so a request made once through the API and once here is one run. Not with `--resume` or `--new` |
| `--consent <flag>` | give one consent the plan needs; repeat it for each. One the plan does not need is refused (exit 2). The flags are `licence`, `large_download`, `metered_network`, `restricted_licence` and `untested_model`: the last is asked for a model nobody here has run, and no policy of an operator gives it |
| `--new` | start a new run although an interrupted setup exists |
| `--events ndjson` | write the run's events to standard output, one JSON document per line, instead of text |
| `--profile <file>` | plan for a recorded machine profile and stop there: a profile of another machine is never set up |
| `--artifact-source <dir>` | take every artifact from a folder; accepted only when the synced release is one trusted for development |
| `--download-rate <bytes per second>` | hold every download to that rate; accepted only when the synced release is one trusted for development, so that a test can stop a download in the act |
| `--max-class <S2\|S3\|S4>` | the highest class an action may have. `S2`, the default, changes only what is yours; `S3` also what needs an administrator — the system still asks, once per action; `S4` also a restart. Also on `fire plan`, to see what a grant would select. The classes are on [Administrators and restarts](/approvals-and-restarts) |
| `--reboot <ask\|later\|now\|delegate>` | what happens when the run has to wait for a restart: `ask` (with a terminal), `later` (without one: Fire never restarts the computer), `now` (asks for the restart after the system's notice; needs `--max-class S4`), `delegate` (a [controller](/managed-mode) restarts it in its own window; no resume is set in your profile, and Fire's service carries the run on when it starts after the restart). Without the flag, the policy in force decides: `delegate` under `reboot: delegate`, `now` under `reboot: self` with S4 granted |
| `--resume <run>` | carry on exactly this run, one that was interrupted or that waits for a restart; what a resume hook runs. Not with `--new`, `--intent`, `--model`, `--workload` or `--device`: the run keeps what it started with |
| `--os-standin <dir>` | stand in for the operating system with the files of a folder — the helper's own checks over a system kept there, the boot, the resume hooks; accepted only when the synced release is one trusted for development, so that a test can carry an elevated or restarting plan out on a machine where nothing may be elevated or restarted |

The plan is printed as `fire plan` prints it. Then every state the run enters is a line, and every action is a line that begins when the action starts and ends when it ends. This is the first path carried out by the test that runs it against a stand-in for the engine and a small file standing for the model — a model of 64 KiB, so the estimate it is calibrated against is absurdly high — with one more value of a setting of the knowledge base's tuning guide stated, which the stand-in makes faster:

```text
$ fire setup --intent balanced --yes --consent large_download
…the plan, as `fire plan` prints it…
EXECUTE
   1/13  fetch       engine.llama-cpp/install · get-engine  ok  (0.0 s)
   2/13  unpack      engine.llama-cpp/install · unpack-engine  ok  (0.0 s)
   3/13  run         engine.llama-cpp/install · version  ok  (0.0 s)
   4/13  run         engine.llama-cpp/install · loads  ok  (0.0 s)
   5/13  fetch       store/model  ok  (0.0 s)
   6/13  service     engine.llama-cpp/serve · register  ok  (0.0 s)
   7/13  service     engine.llama-cpp/serve · start  ok  (1.3 s)
   8/13  http_check  engine.llama-cpp/serve · healthy  ok  (0.0 s)
   9/13  http_check  engine.llama-cpp/serve · generates  ok  (0.0 s)
BENCH
         benchmark of `bench.text-default` begins for `svc_01M7ECCDFXE7NV9YGTJWXCEQ9S`
         record added to bench/results.jsonl: generation 207.1 tokens/s, requirement held, row row_01M7ECCGPC875WFCBN9TSHZFG0
         calibration: speed OK (measured 207.1 tokens/s where the prior gave 1278854.4: its estimates on ram are multiplied by 1.62e-4 from now, over 1 benchmark), buffers BELOW_PLAN; `machine/calibration.json` is replaced
         write_file  calibrate/machine  ok
TUNE
         tuning of `svc_01M7ECCDFXE7NV9YGTJWXCEQ9S` begins: 1 configuration to try besides the plan's (`threads` 4), in a box of 300 s (the policy's); the plan's own measured 207.1 tokens/s
         tried `threads` 1: 512.0 tokens/s, requirement held, record rec_01M7ECCKQGE1M3VK182M278J1N
         write_file  tune/keep  ok
         tuning ended DONE. The best of the configurations measured on a machine that met the benchmark's requirement: 512.00 tokens/s. The engine is left with `threads` 1. (runs/run_01M7ECCCG40XEFHQ0XWWVQA4DM/tuning.json)
VERIFY
  10/13  http_check  engine.llama-cpp/verify · context-applied  ok  (0.0 s)
  11/13  http_check  engine.llama-cpp/verify · sequences-applied  ok  (0.0 s)
  12/13  http_check  engine.llama-cpp/verify · name-applied  ok  (0.0 s)
  13/13  http_check  engine.llama-cpp/verify · generates  ok  (0.0 s)
PUBLISH
         write_file  publish/active  ok
DONE

Done: runs/run_01M7DHSF5MAW2ZAS6BR8XFM8W5. `active.json` names what is set up; `fire undo` takes it back.
```

**Changes that need an administrator, and restarts.** A plan is made at the class you grant. Without `--max-class`, nothing above S2 is planned: where a recipe has a better variant that needs an administrator, the plan takes the one that needs none and says which variant `--max-class S3` (or `S4`) would select instead. With the grant, each step that needs an administrator says so in the plan, with the reason (`needs an administrator: …`): which of the recipe's variants need none and what they would give up, or that none can be used here. The system asks for an administrator once per such action, through `fire-helper` — Fire never sees a password — and nothing that needs one is planned while the helper is not installed. The grant is kept with the approval, so a run that is carried on later has it. [Administrators and restarts](/approvals-and-restarts) has the whole of it: the classes, how each system asks, where the resume is kept, and how an undo reaches these changes.

When an action needs the computer to restart, the run says so, sets a one-time resume in your own profile, and exits 12 with the run's state `WAITING_REBOOT`. Restart when it suits you: the resume carries the setup on after you sign in again, or run `fire setup` (or `fire setup --resume <run>`) yourself. On the same boot it says again that it waits and does nothing; after the restart it clears the resume and goes on. If you decline the system's prompt, nothing of that action happens, the command exits 17, and the next `fire setup` carries the run on.

```text
$ fire setup --intent balanced --yes --consent large_download --max-class S4
…
   5/16  pkg         engine.example/install · runtime  ok  (2.1 s)
   6/16  reboot      engine.example/install · restart  ok  (0.0 s)
fire: action 6 of 16 waits for the computer to restart. Restart it; the setup carries on by itself where it could arrange that, or with `fire setup --resume run_…` (runs/run_…)
```

**Approval and consent.** Nothing is carried out before the plan is approved: in a terminal you are asked, and `--yes` approves without asking. With neither, the command exits 16 and has written nothing but the plan. A plan that fetches something above the release's size threshold, or something with a licence to accept, needs that consent given by name; without it the command exits 16 with the reason `CONSENT_MISSING` and names the flag. The approval is written into `plan.json` once, with who and when.

```text
$ fire setup --intent balanced --yes
fire: nothing was done: the plan needs the consent `large_download`, which was not given: give it with `--consent large_download`
```

**When an action fails.** What follows is what the recipe declares for that step, and nothing else: run it again — at most twice — possibly with one setting changed (for example half the threads); skip it, for a check of a `verify` list only; stop; or go back to the plan, which a person then looks at. The first that applies on this machine is taken, unless the chosen brain picks another of them. The line under the action says what was chosen, by whom, and what changed:

```text
   7/13  service     engine.llama-cpp/serve · start  
         taken back: undo record 5
         taken back: undo record 4
         a declared retry changed what this action is: its effect was taken back, and it is carried out again
         after the failure: retry `without-the-switch`, chosen by default: `first_try` from true to false
   6/13  service     engine.llama-cpp/serve · register  ok  (0.0 s)
   7/13  service     engine.llama-cpp/serve · start  ok  (1.8 s)
```

A setting a retry changes can change an action that had already finished — here the registration of the engine — so that action is taken back and carried out again with it. Nothing outside what the recipe declared is ever done.

**Another way of the same recipe.** A recipe may also declare that, when a step fails, it goes on with another of its variants — another build of an engine, say. The plan shows each such switch it can make on this machine under *if … fails*, with every action that variant would carry out and the digest of that list, and you approve it with the plan, consent included; one it cannot list (another recipe, a variant that does not apply here or needs more than you granted) is a note that says why. When the step fails and the switch is taken, what the failed variant finished is taken back first, newest first — its own way back too, when it declares one — and the other variant's actions are carried out under numbers after the plan's last, then the run goes on. A switch the plan did not list, or a variant whose actions are no longer the ones shown, sends the run back to its review instead, as before.

**When it stops.** A run that stops before its first effect exits 16 when it is about the approval, and otherwise with the reason's own code. Once the plan is being carried out, an action that fails ends the run `FAILED` and the command exits 14 with the action's code as the `reason` — or 23 when what arrived is not what the release pins, 24 when it could not be fetched, 50 when the engine did not become ready. The failed action has taken back its own partial effect; what the run finished before it is still there.

**Estimated again before a large download or a start.** What you approve is what the review showed of each slot: the speed as a range, the context, and the memory it holds on each device. Before the run carries a download that needs `large_download` or starts an engine, it ranks the slot again with what is known now — the calibration this machine has measured since — and holds it to that band. Faster, a longer context or less memory is fine; if the speed now expected is below the low end of the range shown, the context is shorter, more memory is needed on a device, or the model no longer fits, the run goes back to its review before the action and nothing more is done: the command exits 16 with the reason `ESTIMATE_MOVED` and says the figures, the journal keeps them in a `reestimate` note, and `fire setup --new` plans again with them. Such a run is not carried on. A figure that moved and stays within the band is noted and the run goes on. What the run measures itself in `BENCH` does not send it back: by then everything is in place, and the measurement and the calibration say how far it was from the estimate.

**A start refused for memory.** Before an engine is started, Fire checks the memory the plan claims against what is free on each device now; when there is not enough, nothing is started (`MEMORY_NOT_AVAILABLE`, with the device and both figures). The run then estimates the same model again on what is free. If it fits — fewer layers on the card, say — and stays within the band you approved, it is started that way under the same approval and consents, with a `placement` note that says so; nothing new is downloaded for it. Otherwise the note and the error say what was claimed, what was free and what would fit, and the run ends `FAILED` (exit 50): free memory there and run `fire setup` again, and the run is carried on and the start tried again.

On a machine whose processor and graphics processor share one memory, the plan may also state how much of it has to stay available for the system. That amount is worked out again at each start, from what is available then, and a start that would go below it is refused the same way. The error says how much the plan holds, how much has to stay available, how much is available and how much more to free, and whether engines Fire runs hold some of it.

**Carrying on.** `fire setup` on a state root whose newest approved setup is neither done, cancelled nor undone carries that run on, from its own files: an action that finished is never run twice, and one that was in doubt is taken back and run once. The consents and the class granted with the approval are kept with it, so a run carried on by its resume, which gives no flag, has them; a flag given now can add to them. If the release or the machine no longer gives the list the plan recorded, nothing is done (exit 16, `ACTIONS_CHANGED`), and `fire setup --new` plans again; what the earlier run made is found in place.

**The engine is stopped when the command ends**, whatever the outcome: a setup leaves no process behind. [`fire serve`](#fire-serve) is what starts the engine to serve it.

**Stopping it.** An interrupt (Ctrl+C), a request to end from the system, and a console that closes all stop the run the same way, and it stops clean: the action in hand ends as cancelled, every engine the run started is stopped first, the run is `CANCELLED`, and the command exits 13. What the run finished is still there — `fire undo` takes it back, and a new `fire setup` finds it in place. A run that was stopped is not carried on. `fire undo` looks for the same request between two runs, so no run is left half undone.

**A generation is asked the way a program would ask it.** From the `BENCH` state to the end of the run, the setup serves what it is proving on a loopback port the system chooses, behind the same model endpoint `fire serve` gives, opened by a key it makes in memory and that is gone with the run. The check of `VERIFY` that asks for a completion goes through that endpoint and not straight to the engine, so a setup that ends `DONE` has shown that a request to Fire's endpoint answers. The checks that read something only the engine has are asked of the engine.

**With `--events ndjson`** standard output holds the run's events and nothing else: `state_entered`, `candidate_chosen` and `review_ready` while the plan is made, `approved` when the plan is approved (with the class granted and the consents given), then `step_started` and `step_finished` for each action — with `elevation_requested` between them when the action asks for an administrator (`prompt`: `system` or `terminal`, said just before the prompt appears), and `progress` while a download comes in (`done` and `total` bytes, at most four times a second; it is the one event that stands for no journal line) (`service_state` in place of `step_finished` when a service action ended well, and `waiting_reboot` in its place when the action wrote that the run waits for a restart or a new sign-in, with whether the resume hook was set), and `undo_applied` when an action's partial effect was taken back. Each but `progress` is the reading of one line of the run's journal and carries its number. With `--json` the command prints one document when it ends: the run's record, as `run.json` holds it.

It holds the single-writer lock for its whole life. While `fire serve` holds it — once Fire's page has changed something, or while it serves a model — `fire setup` asks the server to plan and carry out the setup instead, and says what it would have said itself: see [a command beside the server](#a-command-beside-the-server).

### Approved by the policy in force

When the policy in force says `risky_steps: auto` — a system-scope install's default, or a controller's policy
([Managed by a controller](/managed-mode)) — and none of `--yes`, `--consent` or `--max-class` is given, `fire
setup` plans at the policy's grant (`S3`, or `S4` when its restarts are Fire's or the controller's) and approves
the plan itself, without asking: only what the review shows, every action within that grant, and the consents the
policy gives — a large download and a metered network always, a licence when the policy accepts plain licences, a
restricted licence only for a restriction it lists. The plan's approval says `by: policy` with the attachment and
its revision. A plan the policy cannot approve stops before its first effect with 16 and `CLASS_NOT_ALLOWED` or
`CONSENT_MISSING`, saying what the policy lacks. The run records the policy it was started under, and a later
change of the policy applies to the next run. In user scope each step that needs an administrator still shows the
system's own prompt.

## fire undo

Takes back what a setup did: with no argument, the newest run that still has effects; `fire undo <run>` for one run; `--all` for every such run, newest first. Each effect is undone from the record that was written before it happened, last effect first. A change that needed an administrator is undone through the helper, behind the system's prompt again, and a run that waits for a restart has its resume removed. `--os-standin <dir>` is accepted as on `fire setup`, and so is `--profile <file>` (below).

**Model files are kept** unless you pass `--models`: a model is the one thing a setup fetches that is of use without the rest. What was kept is printed with the files that hold it and the one command that removes it.

```text
$ fire undo
Undid runs/run_01M7DHT0PK7SVBH4DPEYHAZMG7: 5 effects taken back.
  removed active.json
  service svc_01M7DHT1FBEBN1NRNMTASVP54F: stop
  service svc_01M7DHT1FBEBN1NRNMTASVP54F: unregister
  removed engines/llama-cpp/b12287
  removed the stored file of llama-server-sidecar.b12287.win-x64.cpu
  kept the model file qwen3-6-35b-a3b.gguf.q8-0, in:
    store/blobs/e004beb62507cc25e4f6dec52cbf0cecccf9e9ff63423b803c5c548157304448
    store/refs/e004beb62507cc25e4f6dec52cbf0cecccf9e9ff63423b803c5c548157304448.json
  `fire undo run_01M7DHT0PK7SVBH4DPEYHAZMG7 --models` removes it.

$ fire undo --models
Undid runs/run_01M7DHT0PK7SVBH4DPEYHAZMG7: 1 effect taken back.
  removed the stored file of qwen3-6-35b-a3b.gguf.q8-0

$ fire undo
Nothing to undo: no run has an effect that is still there.
```

**A variant's own way back.** Some changes cannot be taken back from what was recorded — an installer with no uninstaller, a step its recipe marks as such. When the recipe's variant declares its own `rollback` steps, the plan lists them under *how this is undone*, with their class, and they are part of what you approve and of the list's digest; the setup never carries them out. Before the first change of that variant that cannot be taken back, the run records that its way back is owed. When `fire undo` reaches that record — after everything the run did later — it makes the run's list again as `fire setup` does (the same release, this machine probed again, the grant the approval recorded), compares it with the digest the plan recorded, and carries the variant's rollback steps out, each one written in the run's journal; one that needs an administrator goes through the helper, behind the system's prompt. A list that is no longer the one approved — another release in use, another machine — is not carried out: the undo exits 15 with `UNDO_FAILED`, says why, and leaves the record for a later undo. `--profile <file>` reads the list for a recorded machine instead of probing this one, and is accepted only for a release trusted for development.

An undo leaves no empty folder behind that a setup made on the way — `engines/<engine>/`, `store/blobs/` — only the top-level folders such as `engines` and `store` stay.

Runs are undone newest first, because a later run may rest on what an earlier one made: undoing an earlier run while a later one still has effects exits 15 with the reason `UNDO_OUT_OF_ORDER` and names the later run. An `active.json` that a run replaced is put back as it was. After an undo of everything, with `--models`, the state root holds what it held before the first setup, beside the records that only grow: the runs' own folders and the ownership manifest.

**What cannot be undone.** A change the plan showed as one that cannot be undone before you approved it — an installer with no way back, such as the Visual C++ runtime — is left as it is, and the undo says so (`cannot be undone: undo record …, left in place as the plan said before it was approved`); that is no failure. A record that cannot be undone and that the plan did **not** show so is different: the undo takes back everything else, says what it left (`not taken back: undo record …`), and exits 15 with the reason `UNDO_IRREVERSIBLE`, so a script sees that something is still on the machine. With `--json`, each run lists every record that can never be applied under `irreversible`, and those the plan did not show so under `left` — each with its `undo_ref`, the `step` that made it and the record's `reason` — and the document's `reason` says why the command exited 15. `fire undo <run>` names them again for as long as they are there.

It exits 15 when a record could not be applied (`UNDO_FAILED`), and prints what was undone before it. Like `fire setup`, it needs the lock; while `fire serve` holds it, the server undoes the runs instead ([a command beside the server](#a-command-beside-the-server)).

## fire keys

The keys that open the [model endpoint](/model-endpoint). A program that asks this machine for a completion presents one as a bearer token.

```text
$ fire keys create laptop
fire_key_…
key key_01M7DNEX7BM70TPDE18HRKYQV5 (laptop). This is the only time it is shown: Fire keeps its digest, not the key. Present it as a bearer token to the model endpoint.

$ fire keys list
key_01M7DNEX7BM70TPDE18HRKYQV5  laptop  made 2026-11-14T18:35:04.299Z

$ fire keys revoke key_01M7DNEX7BM70TPDE18HRKYQV5
key key_01M7DNEX7BM70TPDE18HRKYQV5 (laptop) is revoked: it no longer opens the model endpoint.
```

**A key is shown once.** Its text is the first line `fire keys create` prints — or the `key` field of its `--json` document — and it is nowhere else: Fire keeps a digest of it, so no list, no log and no file of the state root can show it again. A key that is lost is revoked and another is made.

`fire keys list` reads and takes no lock; it shows each key's id, name, when it was made and, for a revoked one, when. A revoked key stays listed, so that its id is never given to another.

`create` and `revoke` change the key store and take the single-writer lock. While `fire serve` holds it, the server makes or revokes the key instead ([a command beside the server](#a-command-beside-the-server)); while another command holds it, they exit 4 and name the holder. A server reads the key store on every request, so a key made before it started opens it.

## fire attach, fire attachment, fire detach

Attach this machine to a **controller** — a program that looks after machines, such as Ever One — and end it. What
an attachment lets a controller do, and what it never can, is on [Managed by a controller](/managed-mode).

```text
$ fire attach --name "Lab controller" --label site=lab-1 --risky-steps auto --reboot delegate
Attaching this machine to Lab controller gives Lab controller a token of its own. With it, Lab controller can:
…
You can end this at any time with `fire detach`.

Attach this machine to Lab controller? [y/N] y
Attached to Lab controller (att_01M8…, revision 1).
fire_ctl_…
This controller token is shown once: Fire keeps its digest, not the token.

$ fire attachment
Attached to Lab controller since 2026-11-18T12:00:00.000Z (att_01M8…, revision 1, last changed by admin at …).
Labels: site=lab-1
Policy in force:
  risky steps   auto                     (attachment)
  restarts      delegate                 (attachment)
  updates       ask                      (settings)
  licences      none accepted for you    (settings)
  sharing       on                       (settings)
Telemetry to the controller: on

$ fire detach
Detached from Lab controller. Its token and the keys it made no longer work; Fire keeps serving on this machine, and its settings are the person's again.
```

| Command | What it does |
|---|---|
| `fire attach --name <name> [flags]` | attaches, with the policy the flags state; asks you first in a terminal |
| `fire attach --request <file>` | attaches from an attachment request, the document a controller's agent writes |
| `fire attach --change [flags]` | changes the attachment: the flags given replace what they name |
| `fire attach --rotate-token` | gives the controller a new token; the old one ends at once |
| `fire attachment [show]` | the attachment and the policy in force, each part with where it comes from; reads, takes no lock |
| `fire attachment log` | every attach, change, rotation and detach, oldest first, with who made it |
| `fire detach` | ends the attachment; not attached is not an error |

The policy's flags, each optional — a part left out is **your own setting**, which an attachment never changes:

| Flag | Values | Meaning |
|---|---|---|
| `--risky-steps` | `ask`, `auto` | `auto` approves a plan without a click when a review would show it — never anything outside a reviewed recipe; in user scope the system's own prompt still asks |
| `--reboot` | `ask`, `self`, `delegate` | who restarts the machine when a step needs it: you are asked, Fire does, or the controller does in its own window |
| `--updates` | `self`, `managed` | `managed`: only the controller applies a release of Fire |
| `--accept-licences` | `none`, or a list of `plain`, `non-commercial`, `revenue-capped`, `territorial` | the licences accepted on the operator's behalf; a model with a restriction not listed is never planned |
| `--share-results` | `on`, `off` | sharing anonymous results while attached |
| `--telemetry-to-controller` | `on`, `off` | whether the controller may read the metrics and the telemetry feed (on unless off) |
| `--listen-extra` | `<address>[:<port>]` | an address of a private network the model endpoint also answers on, over TLS, to a key |
| `--listen-extra-hostname` | a lower-case name, at most 8 | a host name the extra address also answers to |
| `--label` | `key=value`, at most 32 | the controller's own words; not a place for secrets |

With `--change`, `--unset <part>` (`risky-steps`, `reboot`, `updates`, `licences`, `share-results`) gives a part back
to your setting and `--no-listen-extra` closes the extra address.

**The controller token is shown once.** It is printed on a line of its own — the `controller_token` field with
`--json` — or, with `--controller-token-out <file>`, written into that file alone: a new file, its owner's alone
(mode `0600`; on Windows the access list of a state root: your account, `SYSTEM` and the Administrators group). A
file that exists already is refused, and nothing changes. Fire keeps the token's SHA-256, never the token.
`--controller-token-file <file>` makes a change, a rotation or a detach as the controller; a token that is not the
attachment's exits 41.

**Who is asked.** In a terminal `fire attach` shows what the controller will be able to do and asks. `--yes` answers
for whoever runs it; without a terminal and without `--yes` nothing is attached (exit 2). `--headless` asks nothing
even when a terminal is attached, so it needs `--yes` with it.

**One controller at a time.** Attaching while attached exits 47 with `ALREADY_ATTACHED`: a second controller
replaces the first only after `fire detach`. A change or a rotation while not attached exits 47 with `NOT_ATTACHED`.
A label, a name or a request document outside its limits exits 2 with `BODY_INVALID`; an extra address that is not
a private network's exits 2 with `EXTRA_ADDRESS_REFUSED`.

**Detaching** revokes the keys of the model endpoint the controller made, writes the last line of the log, and
removes the attachment: its token fails from then on, and the policy in force is your settings again. Fire keeps
serving; the runs keep the policy they were started under. While another process holds the state root and serves
nothing for this, the three commands exit 4.

## fire share

What Fire shares with the knowledge base, byte for byte, and the switch. See [Privacy](/privacy) for every field.

```text
$ fire share
Sharing is on by default, and nothing is sent until you choose: `fire share on` or `fire share off`.
When sharing is on, Fire sends the anonymous result rows of its benchmarks — …
Rows queued: 0. Sharing is not open yet: no ingest is named for this build.

$ fire share on
$ fire share preview
Would send to the ingest, for release edge 412 (1 rows, sha256 9c1e…):
{"schema":"ever-fire/share@1","kb":{"channel":"edge","release":412},"rows":[…]}
not shared: rec_01M7… (BEFORE_CONSENT)

$ fire share send
$ fire share receipts
rct_9c1e…  2026-11-18T10:04:11.250Z  1 rows  status 200  sha256 9c1e…
```

| Command | What it does |
|---|---|
| `fire share`, `fire share status` | whether sharing is on, when it was shown and decided, what is shared in one sentence, how many rows are queued, the last exchange and the next attempt; reads only |
| `fire share on` / `off` | prints what is shared, then sets the switch. The first choice records that you have seen it: until then nothing is sent, whatever the default says. `on` shares what is measured from now on — never a backlog; `off` stops at once, and what was queued is never sent. While the machine is [attached](/managed-mode) and its controller's policy states `share_results`, both exit 47 with `SETTING_MANAGED`: the status then says `managed` and `decided_by: controller` |
| `fire share preview` | each envelope the next send would post, as the exact string and its SHA-256, the engine flags left out because the release does not declare them, and each benchmark that will not be sent with its code; reads only |
| `fire share send` | sends now. Exits 16 with `SHARING_OFF` or `SHARING_NOT_SHOWN`, and 27 when the ingest cannot take the rows now or no ingest is open for this build (`INGEST_NOT_OPEN`); the rows stay queued |
| `fire share receipts [--clear]` | the newest 100 exchanges, newest first: the body as sent, its digest, the records it carried, the status and the ingest's answer. `--clear` deletes them; what was sent stays sent and is never sent twice |

A benchmark is not shared when it has no row (`NO_ROW`), its profile's requirement did not hold (`REQUIREMENT_NOT_HELD`), it was measured on battery (`ON_BATTERY`) or while throttled (`THROTTLED`), it states no release (`RELEASE_NOT_STATED`), its model is not pinned by the release, or, for a model nobody had run before, is not a build of the release's candidates as you took it (`MODEL_NOT_PINNED`) or its engine not in it (`ENGINE_NOT_IN_RELEASE`), its engine drafted tokens ahead, which a shared row cannot say yet (`DRAFTING_NOT_IN_ROW`), the release was trusted for development (`DEVELOPMENT_TRUST`), it was measured before you chose or while sharing was off (`BEFORE_CONSENT`, `SWITCH_OFF`), it is more than 30 days old (`TOO_OLD`), the ingest refused it for good (`REJECTED_BY_INGEST`) or took it already (`ALREADY_SHARED`), or a text field would not pass the row's schema (`FIELD_REFUSED`).

`on`, `off`, `send` and `receipts --clear` take the single-writer lock. While `fire serve` holds it, `on`, `off` and `send` are asked of the server when it serves `sharing` ([a command beside the server](#a-command-beside-the-server)).

**No ingest is open yet.** The ingest's address is compiled in per channel, and none is named until its hosts are; until then `fire share send` exits 27 with `INGEST_NOT_OPEN` and the rows stay on this machine. A build that is not a release build also reads `sharing.endpoint` from `config.json` — HTTPS, or a loopback address — for a local ingest in tests and demos.

## fire status

What is set up on this machine, read from the state root. It never writes and takes no lock.

```text
$ fire status
state root:  …
lock:        held by process 40996 (serve)
set up:      text — model.qwen3-6-35b-a3b on engine.llama-cpp, instance svc_01M7DNEF1J3N0ZKW0KXXHS7YFT, by runs/run_01M7DNEE98BDTEM1TA7KJS63DW
instances:
  svc_01M7DNEF1J3N0ZKW0KXXHS7YFT  text  llama-server  running at 127.0.0.1:54516 (process 44432)
    confined:  network: landlock, writes: none (NOT_ASKED, TCP_ONLY)
    runs as:   Fire's own account
```

It shows who holds the state root, what `active.json` names, every registered service instance with its slot and its definition, and a setup that was interrupted and that `fire setup` would carry on. An instance is shown as running when the process that holds the state root has a process recorded for it: only that process can own a running engine, and an engine ends with the process that started it. The address shown is the engine's own loopback port, for the person who runs the machine; programs ask the model endpoint, never that port.

`confined` is what keeps the running engine off the network, as the Fire that started it recorded what it applied — never what it meant to: `landlock` (the Linux kernel's rules, from Linux 6.7 for the network), `profile` (a sandbox profile on macOS), `firewall` (a rule of the Windows firewall) or `none`, followed by the codes of anything less than whole. An engine is kept off the network unless its definition in the knowledge base says it needs it; one that talks to itself over the loopback address is not confined on Linux, whose rules name ports and not addresses (`LOOPBACK_BY_PORT`). On a kernel without the rules, or a Mac without the sandbox tool, the start goes on and the code says so (`LANDLOCK_NO_NETWORK`, `LANDLOCK_UNAVAILABLE`, `SANDBOX_TOOL_MISSING`). On Windows the rule is one of the system's firewall, which needs an administrator: a plan made with `--max-class S3` and the helper installed adds it, for an engine whose definition says it opens no connection, right before the engine is first started, and `fire undo` takes it away; without that, the engine is not confined there (`FIREWALL_RULE_ABSENT`). Whether the rule is in place is read at every start. A record written by an older Fire says `not recorded`. `--json` carries the same as `confinement`. `runs as` is the account the running engine runs as: for an install for the whole machine, the engines' own account (`ever-fire`, `_everfire`, `EverFireEngine`), and otherwise `Fire's own account`; `--json` says `account` only for the former. [Engines kept off the network](/confinement) says what each system applies and what stays unconfined.

While `fire serve` is running on the state root, `fire status` asks it, on the address it recorded when it took the lock, and shows what only it knows: what state the setup is in (`ready`, `degraded`, `new`, or `setting up` and `tuning` while it carries a run Fire's page started), each instance's state, and each model as the endpoint serves it.

```text
$ fire status
state root:  …
lock:        held by process 20624 (serve)
set up:      text — model.qwen3-6-35b-a3b on engine.llama-cpp, instance svc_01M7E3ZGTQX3WEWBCCN38SPZZJ, by runs/run_01M7E3ZFWE0VDRAJVNHZK73V69
instances:
  svc_01M7E3ZGTQX3WEWBCCN38SPZZJ  text  llama-server  ready, running at 127.0.0.1:55139 (process 36804)
server:      the local API at 127.0.0.1:55138, ready
  text  model.qwen3-6-35b-a3b  serving
```

It exits 52 when an engine was stopped after restarting too often and 50 when one failed to start, and prints the same document either way. With no server running, it says what the files say: whether a running instance is ready is known only to the server that owns it.

A server that loads models [on demand](/model-endpoint#models-loaded-on-demand) adds its ledger: one line per model — whether it is kept loaded or loaded on demand, its state, and, where they apply, how many requests it is answering, since when it is idle, why it was last unloaded and why its last load was refused — and one line per device, with what is held of what the plan may use there and what the machine says is free now. A model that is not loaded is no fault: the exit code does not change for it. `--json` carries the same as `server.residency`.

```text
  text  model.qwen3-6-35b-a3b  serving
  stt  model.whisper-base  not loaded: the first request for it loads it (ON_DEMAND)
residency:   a model loaded on demand is unloaded after 300 s idle
  text model.qwen3-6-35b-a3b: resident, ready
  stt model.whisper-base: on demand, stopped, last unloaded idle
  ram: 21.40 GiB of 27.00 GiB held, 9.12 GiB free now
```

A model loaded on demand that is not loaded now is not a model the server fails to serve: its line says that the
first request for it loads it. (Under a setup made before models were loaded on demand, which gives no memory to
load one in, it says `not serving: ON_DEMAND`.)

## fire models

Loads or unloads a model through the `fire serve` that serves it: the memory the setup's plan may use is the
server's to count, so without one of this state root the command exits 4.

```text
$ fire models load model.whisper-base --wait
stt model.whisper-base: on demand, ready
$ fire models unload model.qwen3-6-35b-a3b
text model.qwen3-6-35b-a3b: resident, stopping, last unloaded by hand
```

A load is subject to the same count as a request's: it may unload idle models loaded on demand to make room,
and is refused when it cannot. Without `--wait` the command returns once the server has taken the request;
with it, it follows the model until it is ready (or, for `unload`, until its memory is given back), for at most
`--timeout` seconds (600). A load that is refused exits 45 (`NO_ROOM`, or `LOADING` when the time is up) or 51
(`MEMORY_NOT_AVAILABLE`, `LOAD_FAILED`), and a load whose engine was stopped after restarting too often exits 52
(`DEGRADED`); a model that is not set up exits 44. A model kept loaded that is
unloaded by hand stays unloaded — the model endpoint says `NOT_RUNNING` for it — until it is loaded by hand
or the server starts again.

`fire models --untested [--search <words>] [--limit <n>]` lists the release's model candidates: models of the
hub the knowledge base pinned and nobody here has run, fetched by `fire kb sync --candidates`. The most
downloaded come first, on the list's own scale, then by repository; `--search` keeps those whose repository,
or the one it was made from, holds every word, in any letter case; `--limit` is 20 unless given. Each is
printed as **not yet tested**, with its builds, its licence as the knowledge base states it and whether the hub
gates it. Nothing is ranked or chosen, and nothing is fetched: a list not on this machine exits 20
(`CANDIDATES_NOT_FETCHED`). `fire plan --model <repository>` plans one.

## fire engines verify

Checks every file of each engine that is set up — or of the one named, `fire engines verify <service_id>` — by
its size and its SHA-256 against the record Fire wrote when it unpacked the engine or built its Python
environment. A start checks only the program's own bytes and the sizes of the other files; this command reads
every byte, so on a Python environment of tens of thousands of files it takes as long as reading them.

```text
$ fire engines verify
svc_01JD3W5N8Q0000000000000001 llama-server: 3 files, 0.04 GiB read, same
svc_01JD3W5N8Q0000000000000002 whisper-server: 21894 files, 1.37 GiB read, 1 differ
  lib/python3.12/site-packages/example/__init__.py: digest
```

What differs is said per file: `missing`, `not_a_file` (a folder or a link where a file was), `size` (with both
sizes), `digest`, `not_a_link` (something else where the archive's link was), `link_target` (a link that holds
other text than the archive's, or names nothing the folder lists), or `unreadable`. A file next to them that the record does not list — a configuration a setup
wrote — is not a difference. An engine that runs as a container is listed and not checked: its image is
compared with its pin by the container runtime at every start. The command exits 0 when nothing differs, 23
(`reason` `MANIFEST_MISMATCH`) when something does, and 44 for an instance that is not set up. It takes no lock
and changes nothing, so it can run beside `fire serve`. `--json` prints `{ "engines": [...] }`, each with its
`service_id`, `definition`, `kind` (`program` or `container`), `folder`, `files`, `bytes`, `checked` and
`differs`.

## fire serve

Serves the [local API](/local-api), [the model endpoint](/model-endpoint) and Fire's page — Setup and the
[dashboard](/dashboard) — on `127.0.0.1` until you stop it. It needs a state root. With no model set up it changes
nothing and holds no lock, so other commands keep working while it runs. With a model set up it starts that
model's engine, holds the state root's lock while it runs, and the engine ends when the server does. Stop it with
Ctrl-C, a termination signal, by closing its console or with [`fire stop`](#fire-stop): it stops its engine in
order and exits with code 0.

```text
$ fire serve
listening on http://127.0.0.1:3473/fire/v1 (process 4242); the setup page writes through it; every request needs the token in /home/sam/.local/share/ever-fire/admin.token; the model endpoint at http://127.0.0.1:3473/v1 has no model set up and says so to every request
```

The line ends with what the model endpoint does for each model that is set up: the models it serves now, the
models [loaded on demand](/model-endpoint#models-loaded-on-demand) that a request loads when it first asks for
them, and each model it does not serve with why — for example `serves model.qwen3-5-4b; loads
model.whisper-base and model.soprano-1-1-80m when a request first asks for each`. With `--json`, `engines`
carries each slot with `serving` and, when it is not serving now, `reason` (`ON_DEMAND` for a model loaded on
demand that is not loaded yet).

While it runs, the server samples the machine's load and, while it holds the state root's lock, keeps those
samples, the model endpoint's requests per minute and its own events on this machine: they are sent nowhere
([Privacy](/privacy)), and the local API serves them ([Telemetry](/local-api#telemetry)). It also checks for a new
release of Fire by itself, five minutes after it starts and then once a day, while `updates.check` is on and updates
are not managed ([Releases, updates and the service](/updates)).

`--port <n>` chooses the port (`0` takes any free one); `--log-requests` writes one line per request on standard
error. There is no flag for the address: it is always the loopback address, and a settings file that names
another one stops the command with code 46 rather than being obeyed or ignored. What the API serves and what
protects it is on [its own page](/local-api).

`--kb-source <dir>` and `--kb-keys <dir>` are handed to every knowledge-base sync Fire's page asks for, as
`fire kb sync` takes them. For a release trusted for development only, `--artifact-source <dir>`,
`--os-standin <dir>`, `--download-rate <n>` and `--profile <file>` are handed to every run the page carries, as
`fire setup` takes them; `--profile` also makes saving the machine's profile save that recorded one instead of
measuring this machine. `--telemetry-replay <dir>` makes the server's sampler play back the recorded card
readings of a folder — one `*.txt` file per reading, in name order, round and round, each beginning with a line
that names the tool or file it was recorded from — in place of this machine's cards, so a card's charts can be
drawn on a machine without one; every sample it writes says `"replayed": true`. Each of the five is refused,
before the server listens, for any other release.

`--update-source <dir>` and `--update-keys <dir>` make the server's checks for a new release of Fire, and the update
its page applies, read releases from a folder and check them against the keys there, as
[`fire update --from <dir> --update-keys <dir>`](#fire-update-fire-install-fire-service) does: what is applied is marked `development` and
never raises the floor. With a registered service, an update applied this way is watched as any other — committed
once the new program serves, rolled back when it does not. `--update-keys` is accepted only with `--update-source`.

`--open` opens Fire's page in your browser once the server listens, with a session of its own. The page opens on
Setup while there is a setup to do or to finish, and on the dashboard's Overview once there is not
([Which area opens](/dashboard#which-area-opens)). On a machine with no state root yet it creates one first, as
`fire state init` does — it is the way to start the first setup. When no browser can be started, the page's
address is printed on a line of its own: it works once, and for one minute.

### A command beside the server

Once `fire serve` holds the state root's lock — it serves a model, or Fire's page has changed something — it
keeps it until it stops. `fire setup`, `fire undo` and `fire keys create|revoke` are then not refused: each asks
the server to do what it would have done itself. Before the server is sent the admin token, it has to prove on its
port that it is this state root's server (as for [`fire open`](#fire-open)); a program that cannot is sent
nothing, and the command exits 4 as before. The
same holds for a server that does not serve the command (an older one).

- `fire setup` sends the plan (`--intent`, `--workload`, `--model`, `--max-class`, `--device`, `--slots`), or the
  carrying on of an interrupted setup (`--resume`), prints the plan, asks for the approval as it always does
  (`--yes`, `--consent`, `--reboot`), and then prints each line of the run as the server carries it out and exits as it
  would have: 0 when the run is `DONE`, 12 when it waits for a restart, 13 when it was stopped, the failed
  action's code when it failed. Ctrl-C asks the server to cancel the run, and the command waits for it to end.
  A run that stops to ask a question, or to wait for its brain, is answered on Fire's page (`fire open`).
- `fire undo` chooses the runs as it always does, and the server undoes each; the output and the exit are the
  command's own.
- `fire keys create` and `revoke` are carried out by the server; the key's text is still shown once, here.

A flag that says how the machine is reached — `--profile`, `--artifact-source`, `--os-standin`,
`--download-rate`, `--brain` and `--fast` of `fire setup`, `--os-standin` and `--profile` of `fire undo` — belongs
to the server, which uses the ones it was started with: with the server running, the command refuses them with
exit 2. `fire plan`, `fire kb sync`, `fire brain set` and the other commands that write are still refused with 4
until the server stops; Fire's page does what they do.

`fire status` asks the server for the same proof before it sends it the token; a program on that port that
cannot give it is sent nothing, and the files are read as when no server answers.

On a busy machine a request can reach the server after its five seconds for the headers, and the server answers
`408` (`REQUEST_TIMEOUT`). A command then sends the same request once more, at once, when that is safe: a request
that only reads, and a plan or a new key, which go under the same key again so that the server never makes two.
Anything else — a resume, an approval, a cancel, an undo, a revoke — is not sent twice: the command exits 45 with
`REQUEST_TIMEOUT`, and you run it again.

## fire open

Opens Fire's page on the Fire server of this state root in your browser, with a session of its own. The page
holds Setup and the [dashboard](/dashboard), and opens on the dashboard's Overview once setup is done. The
server is the one that holds the state root's lock, or the one on the port in the settings (3473 unless you
changed it).

Before it is sent anything secret, the program on that port has to prove that it is this state root's server:
it is sent a random challenge and must answer with a value only a holder of the root's admin token can make. A
program that cannot is sent nothing more, and the command exits 40 with `NOT_THIS_ROOTS_SERVER` — stop that
program and start Fire with `fire serve --open`. When nothing answers at all, it exits 40 with
`SERVER_NOT_ANSWERING`.

```text
$ fire open
Opened the setup page of the Fire server on port 3473 in your browser. Its address works once; `fire open` makes a new one.
```

`--port <n>` names the server's port instead: the one `fire serve --port 0` printed, for a server that has not
changed anything yet and so holds no lock that would name it. It is proven like any other port.

`--no-browser` prints the address instead of opening it (with `--json`: `{"address", "base_url", "server_id",
"expires_in_s"}`, where `server_id` is the `srv_…` id of the server the address opens a session on, as its
status gives it). The address carries a launch token in its fragment: it opens one session, once, within one
minute, and the page removes it from the address bar as soon as it has read it. Do not paste it anywhere but a
browser on this machine.

## fire stop

Asks the Fire server of this state root to end in order, and waits until it has. The server ends exactly as an
interrupt in its terminal ends it: a run it carries is cancelled, and every engine is stopped before it exits (see
[Ending the server](/local-api#ending-the-server)). It works the same way on every system, with no signal.

```text
$ fire stop
the server (process 4242) has ended
```

The server it asks is the `fire serve` that holds the state root's lock — the service's, or one you started that
serves a model or that Fire's page has changed something through. A server nothing has been written through holds
no lock: when none holds the state root, the command asks on the port your settings name (`listen`, 3473 unless
you changed it), where the service and a plain `fire serve` listen. Either way the server has to name `shutdown`
in its `api_features` and, as with [`fire open`](#fire-open), to prove that it is this state root's server before
it is sent the admin token. When no such server answers, the command exits 40 with `SERVER_NOT_ANSWERING`; a
`fire serve` you started with `--port` on another port, and that holds no lock, is stopped in its own terminal.

It waits up to 60 seconds, until the server has let go of the lock and its port is closed, and exits 1
if the server still runs then. With `--json` it prints `{"stopped": true, "pid": …}`; `pid` is `null` for a server
that held no lock.

## Output

Without `--json`, a command prints short text. An error is one line on standard error that starts with `fire:`.

With `--json`, a command prints exactly one JSON document on standard output. On failure the document is an error:

```json
{"error":{"code":"state_locked","exit_code":4,"holder_pid":4242,"message":"the state root is locked by process 4242"}}
```

A knowledge-base refusal adds `reason`, which is the knowledge base's own name for the check that failed. A script branches on that rather than on the message:

```json
{"error":{"code":"kb_integrity","exit_code":21,"reason":"BUNDLE_HASH_MISMATCH","message":"the knowledge-base release was refused — BUNDLE_HASH_MISMATCH: kb-1-edge-7.tar.zst does not match the hash the manifest signed"}}
```

Fields are only ever added to these documents. A script should ignore fields it does not know.

## Exit codes

| Code | Name | Meaning |
|---|---|---|
| 0 | | success |
| 1 | `failed` | an unexpected failure |
| 2 | `usage` | the command line, or an environment variable, is wrong |
| 3 | `state_not_initialised` | the command needs a state root and there is none |
| 4 | `state_locked` | another process holds the single-writer lock |
| 5 | `state_unsupported` | the state root was written by a newer Fire, or a file in it is damaged |
| 6 | `permission_denied` | the state root cannot be read or written with your rights — including a system root on Windows asked for from a terminal that does not run as an administrator |
| 7 | `unsupported_platform` | the command is not available on this system or scope yet |
| 10 | `plan_incomplete` | a plan was made and leaves a slot undecided: nothing met what was asked for on this machine, or no recipe of the chosen engine can be carried out here (`reason`, for example `VARIANT_NONE`, `DEVICE_NOT_SELECTABLE`, or `CLASS_NOT_ALLOWED` where only a higher `--max-class` would select a variant). The output says why and what would |
| 11 | `pick_refused` | the model picked with `--model` did not pass the checks. The output says why, with that model's fit and estimate, and the plan it prints is the one from before the pick: it is not a plan for that model |
| 12 | `reboot_needed` | the setup waits for the computer to restart, or for you to sign in again; it carries on after it — by itself where it could arrange that, or when you run `fire setup` |
| 13 | `cancelled` | the run was stopped; what it had finished is still there |
| 14 | `step_failed` | an action failed while a setup was being carried out; `reason` is the action's code |
| 15 | `undo_incomplete` | an undo was refused or stopped, or left a change the plan did not say it would; `reason` says why (`UNDO_OUT_OF_ORDER`, `UNDO_FAILED`, `UNDO_IRREVERSIBLE`) |
| 16 | `approval_needed` | a setup stopped before its first effect: the plan is not approved, a consent it needs was not given, or the list is not the one that was approved; `reason` is the action's code |
| 17 | `elevation_needed` | an action needs an administrator and was not given one: the system's prompt was declined, or none could be shown here. Nothing of that action happened, and `fire setup` carries the run on; `reason` is `ELEVATION_DECLINED` or `ELEVATION_UNAVAILABLE` |
| 18 | `update_rolled_back` | an update of Fire was applied, failed its health check, and the release before it serves again |
| 20 | `kb_not_synced` | no knowledge base has been synced yet |
| 21 | `kb_integrity` | a knowledge-base release was refused; `reason` says which check failed |
| 22 | `kb_unavailable` | the knowledge base could not be fetched |
| 23 | `artifact_integrity` | what arrived, or what is on disk, is not what the release pins — `fire engines verify` found a file that is not what was unpacked or built (`MANIFEST_MISMATCH`) |
| 24 | `download_unavailable` | an artifact could not be fetched; the setup can be carried on |
| 25 | `release_integrity` | a release of Fire was refused; `reason` says which check failed (see [Releases and updates](/updates#what-fire-checks)) |
| 26 | `release_unavailable` | no release of Fire could be had: offline, no release on the channel or for this computer |
| 27 | `sharing_unavailable` | `fire share send` could not hand the rows over now: `reason` is `OFFLINE`, `TIMEOUT`, `HTTP_STATUS`, `CONNECTION_NOT_SECURED`, `INGEST_RATE_LIMITED`, `INGEST_UNAVAILABLE`, or `INGEST_NOT_OPEN` when this build knows no ingest; the rows stay queued |
| 30 | `brain_unavailable` | the chosen brain could not be reached |
| 31 | `brain_invalid_output` | the brain answered something the action schema refuses |
| 32 | `brain_rate_limited` | the brain asked for fewer requests |
| 33 | `brain_auth` | the brain refused the credentials |
| 34 | `brain_timeout` | the brain took too long to answer |
| 37 | `auth_failed` | signing in to Ever did not finish |
| 40 | `server_unreachable` | the command needed the Fire server of this state root and none answered as one; `reason` is `SERVER_NOT_ANSWERING`, or `NOT_THIS_ROOTS_SERVER` when what answered could not prove it holds this root's token — it was not sent the token |
| 41 | `unauthorised` | a controller token that is not the attachment's, or one that has ended (`fire attach`, `fire detach` with `--controller-token-file`); nothing more is said |
| 44 | `not_found` | the server has nothing of that name: `fire models` named a model that is not set up, or `fire engines verify` an instance that is not |
| 45 | `overloaded` | what was asked cannot be done now and may be asked again: no room for a model, or its load still under way |
| 46 | `listen_failed` | `fire serve` could not listen; `reason` says why |
| 47 | `conflict` | the local API refused a request that cannot be carried out now — another operation is carried, an `Idempotency-Key` was used for another request, a run is not in a state that takes it; `reason` says which and `holder` names what holds the machine |
| 48 | `service_failed` | the service — per user, or the machine's at system scope — could not be registered, started or stopped; `reason` says why — `SERVICE_MANAGER_UNAVAILABLE` where the account (or a machine systemd did not boot) has none |
| 50 | `engine_start_failed` | the engine's process did not become ready |
| 51 | `engine_unavailable` | no engine is serving what was asked for: a load by `fire models` failed, or the memory it needed was not there |
| 52 | `engine_degraded` | the engine was stopped after restarting too often |

**A setup's code depends on when it happens.** Before the first effect of a run, 16 is about the approval, the consent or the list, and anything else keeps its own code — 23 for a folder that is no longer what was unpacked, 10 for a list this build cannot finish. Once the plan is being carried out, a failed action exits 14 with its code as the `reason`, unless one of 13, 15, 17, 23, 24 or 50 says more.

**The engine codes.** `fire status` exits 50 when an engine failed to start and 52 when one was stopped after restarting too often. `fire models load --wait` exits 51 when the load failed or its memory was not there, and 52 when the model's engine was stopped after restarting too often.

Codes 19, 28, 29, 35, 36, 38, 39, 42, 43, 49 and 53 to 59 are reserved for setup runs, the rest of the integrity checks, the brain, the server and the engine. 41 to 45 are the codes the [local API](/local-api#errors) refuses a request with; 41 is the first a command returns. A number is never reused.

The exit code says what kind of thing happened; the `reason` says which. Every reason code — why a setup stopped, why a model was kept out of a plan, what is less than whole about a confinement — is listed with its meaning on [Reason codes](/reason-codes).

## fire update, fire install, fire service

Checking for a release of Fire, making a placed program an install, and the service — per user, or for the whole
machine with `--scope system` — are on [Releases, updates and the service](/updates). At system scope, `fire
install`, `fire uninstall` and every `fire service` command but `status` are an administrator's: anyone else is
refused with exit 6, `SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR`, before anything is changed. The two that register the
service refuse a `fire` that someone else could replace, with exit 6, `SYSTEM_SERVICE_PROGRAM_REPLACEABLE`. `fire install --scope
system` also makes the account engines run as — `ever-fire` on Linux, `_everfire` on macOS, `EverFireEngine` on
Windows — after the attachment and before the service, `--no-service` included. One of that name already on the
machine is used only when it is an ordinary account that cannot sign in; one that is an administrator (user id 0, a
member of `root`, `sudo`, `wheel` or `admin`, or of the Administrators group on Windows) or has a shell that signs
in is refused with exit 48 and the reasons.
`--json` says `engine_account` with its `name`, whether this install `made` it, `built` (`true` on every
system), and `device_groups`: on Linux, those of `render` and `video` the account is in, which a card's device
files may belong to — the install puts the account it makes in the ones the machine has, and leaves an account
that was there as it is. An account that cannot be made exits 48, `SERVICE_REGISTER_FAILED`, with the install kept; on Windows
what was made of it before the failure is removed again. See [Confinement](/confinement#for-the-whole-machine).

`fire service install --scope system` also creates the engines' account if it is missing. It first checks
that the service manager is available, locates the service program and locks the state root.
If another Fire process holds the lock, wait for that process to finish before retrying.

`fire install` and `fire service install` exit with code 2 before making changes if the requested scope
differs from the one recorded in the state root. Use the recorded scope or choose another root with
`--state-dir`.

When Fire cannot read the install record, it refuses to start engines or run their setup steps.
Check that the account running Fire can read the state root's `fire.json` before retrying.

For a [controller](/managed-mode): `fire install --headless --attach-request <file> --controller-token-out <file>`
attaches the machine with that attachment request once the state root is made and before the service is
registered; the token goes into the new owner-only file and is never printed, and with `--headless` the file is
required (exit 2 without it, and nothing is installed). In a terminal without `--headless` the attachment is shown
and asked, as `fire attach` asks. `--headless` on `fire update`, `fire undo` and `fire uninstall` asks nothing on a
terminal; `fire update --downgrade --headless` exits 2, because a downgrade is a person's to agree to.

Taking Fire off the machine is [`fire uninstall`](#fire-uninstall),
below; ending the server is [`fire stop`](#fire-stop).

## fire uninstall

Takes back what Fire did on this machine, then says what is left to remove. The installers' own uninstall runs it
first; the whole story, with what the installers remove after it, is on [Installing](/installing#uninstall).

In order, it stops the service (the machine's, with `--scope system`), detaches the machine from its [controller](/managed-mode) when it is
attached (as `fire detach` does), takes back every setup as `fire undo --all` does, and removes the
service's registration. If the undo stops, the command stops there and says why: nothing else is uninstalled.
Model files and the state root are kept unless you ask.

```text
$ fire uninstall
Fire's setups are taken back; the service is removed
left: /home/sam/.local/share/ever-fire: your state root, kept (fire uninstall --purge --yes removes it)
left: …
```

| Flag | Meaning |
|---|---|
| `--purge` | also remove the state root: settings, journals, keys. Its model files and downloads are kept. Needs `--yes` |
| `--purge-models` | with `--purge`, remove the model files and downloads too |
| `--remove-program` | remove the program files the install manifest lists, on Linux and macOS. On Windows the uninstaller removes them once this command has ended |
| `--yes` | say yes to what cannot be undone: `--purge` |

`--purge` without `--yes` is a usage error (exit 2), and nothing is done. When another Fire process still holds the
state root — a `fire serve` you started, a setup — the command exits 4 and uninstalls nothing: end that process
and run it again. The helper, where it is placed, is listed with whether it may go: it is kept while its ledger
lists a change still on this machine. A system-scope install is taken back with `--scope system`, run as root or
from a terminal started with "Run as administrator": the machine's service is stopped and removed in the same
order, and then the engines' account (`engine_account_removed` with `--json`), once what it owned in the state root
is given back to the administrator — only when Fire's install made it, as `fire.json` records; one that was there
before is given back its share and kept (`engine_account_kept`). An account the system will not remove is listed
under `left` with the command that removes it by hand.

## What comes next

Installers and desktop bundles are built with every change, each build a pre-release; nothing is offered on
`beta` or `stable` yet. A controller attaches this machine
through the commands above — see [Managed by a controller](/managed-mode); [Ever One](/with-ever-one) is the first.
See the [Roadmap](/roadmap).
