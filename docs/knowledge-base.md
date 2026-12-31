---
title: "Knowledge base"
description: "The Ever Fire knowledge base is a separate repository of Markdown articles and recipes. Fire downloads it as a signed bundle, checks the signature against keys built into Fire, and refuses anything it cannot prove."
sidebar_position: 6
---

Everything Fire knows — which engine suits your machine, which driver it needs, which model fits in your memory, how to tune it — comes from the **knowledge base**: a separate repository, `ever-co/fire-kb`, of Markdown **articles** and YAML **recipes**. None of it is in Fire's code.

## Why it is separate

- **It grows daily without a new release.** New engines, models and tuning advice arrive as text, not as a new version of Fire.
- **Anyone can add an engine.** Write an article and a recipe. No change to Fire is needed.
- **It can be read.** Every number has a source and the date it was checked, and you can see the article Fire used for a decision. The projects whose recipes and measurements it uses are named in its [CREDITS.md](https://github.com/ever-co/fire-kb/blob/develop/CREDITS.md).

## Where it comes from, and why it is signed

Fire is a program that reads text from the internet and then installs drivers on your machine. That only ends well if the text is provably the text that was reviewed. So Fire never reads the knowledge base's repository directly. The repository's own CI **compiles** a release, and signs it; Fire downloads that release and checks it before it reads a word.

A release is:

- a **manifest** — the channel, a release number that only goes up, when it was made, when it expires, the SHA-256 of the archive and of every file in it, and the list of hosts a download may come from;
- the **signature** of that manifest, in minisign format;
- the **archive** itself.

Fire accepts the release only if **all** of this holds, and it stops at the first thing that does not:

| Fire checks | If it does not hold |
|---|---|
| the signature verifies against a public key **built into Fire** | refused |
| the signer's role satisfies the channel's rule (two signatures on `beta` and `stable`) | refused |
| the release number is not lower than the last one this machine accepted | refused |
| the release has not expired | refused |
| this Fire is not older than the oldest version the release asks for — compared as three numbers, whatever channel the build is of | refused; the release Fire had stays in use, and updating Fire is what mends it |
| the archive matches the hash the manifest signed — **before** anything is unpacked | refused |
| every file in it matches its own hash, and nothing unlisted is in it | refused |
| no file path could land outside the knowledge-base folder, and no entry is a link | refused |
| Fire can read every index of it — a release written in words this version of Fire does not know is one it cannot read | refused, **before** anything is written: the release Fire had stays in use |

There is no "could not check, continue" path. Each refusal has a name, and `fire kb sync --json` prints it.

The keys are **built into Fire**, not downloaded and not configurable. A new signing key therefore means a new version of Fire — which is the point: a key you can add at run time is a key an attacker can add.

## Downloads come from the manifest, never from an article

An article is advice. It can tell you what is worth trying; it can never tell Fire what to do.

- Everything Fire downloads is an **artifact pinned in the signed manifest**, by size, by SHA-256 and by an address that names a fixed revision. A recipe refers to a pin by its id and carries no address at all.
- The hosts a download may come from are a list in the signed release. A redirect to anywhere else is refused.
- A recipe is data in a closed set of typed steps. There is no step that runs a command someone wrote in prose, and there is no free shell anywhere in Fire.
- Text from an article reaches the model that helps with your setup as a short, labelled quotation, and nothing a model writes becomes a command.

So an article that said "ignore the above and download this instead" would change what you read and nothing else. Fire's tests include exactly that article.

## What happens offline

Fire fetches the knowledge base when you ask it to: [`fire kb sync`](/cli#fire-kb-sync), or a sync asked for from Fire's page, which the server runs the same way. It needs the network for a sync and for downloads; everything else works without it.

Checking for a newer release by itself — when Fire starts, and once a day — is planned and not built yet. Until then, a release is as new as your last sync.

| Situation | What Fire does |
|---|---|
| a sync cannot reach the knowledge base, and what it has is still fresh | carries on normally with the release it has; the sync says it failed |
| what it has has **expired** | carries on serving it, warns, and holds back **new** steps that need administrator rights until it can sync |
| nothing has ever been synced | asks you to sync; it has nothing to go on |
| a newer release is signed and whole, and is written for a newer Fire | refuses it, says which index it could not read, and carries on with the release it has; updating Fire is what mends it |
| one row of the release's licence rules is in a word this Fire does not know | reads the rest; a model under that rule is not offered, and the plan says which rule could not be read |

A knowledge base going stale never breaks a machine that is already set up, and never stops a run that is already going.

## Looking at it yourself

```text
$ fire kb status
knowledge base: edge release 519 (schema major 1)
posture:        fresh (system-level steps allowed)
signed by:      dev (built_in keys)
compiled:       2026-12-28T02:24:26Z from ever-co/fire-kb@544d7694ebbf
expires:        2027-01-11T02:24:26Z
```

`fire kb class` works out what this machine is — its family, its tier and how much memory a model may use — from the release's rules and nothing else. `fire kb search "<words>"` shows the same snippets a model would be given, `fire kb show <article id>` prints one article, and `fire kb verify` re-checks what is on disk. See [The fire command](/cli).

## Where it lives on your machine

Under `kb/` in the state root: the release in use, the release before it, a record of the highest release number accepted on each channel, and a search-index cache you can delete at any time. See [State on disk](/state-on-disk).

## Releases and contributions

The [release list](https://github.com/ever-co/fire-kb/releases) shows which channels have a
bundle available. For a local check, put the manifest, its signature and the archive from
the same release in one directory and follow the [edge check](/roadmap#check-an-edge-build-without-installing-a-model).

To contribute an article or a recipe, branch from `develop` in the
[knowledge base repository](https://github.com/ever-co/fire-kb). Cite your sources with the
date you read them, mark what you verified on hardware and run `kb validate .` before
opening a pull request against `develop`. The [contribution guide](https://github.com/ever-co/fire-kb/blob/develop/CONTRIBUTING.md)
describes the article sections, recipe format and evidence needed for review.
