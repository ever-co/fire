---
title: "Roadmap"
description: "The phases of Ever Fire in plain words: research, knowledge base, specifications, then the build, milestone by milestone."
sidebar_position: 12
---

Ever Fire is in development. Pre-releases are published for testing; there is no stable release yet. There are no dates on this page.

## Phases

1. **Research.**
2. **Knowledge base.** See [Knowledge base](/knowledge-base).
3. **Specifications.** Behaviour is written down before it is built.
4. **Build.**

## The build, in order

0. **Foundations — built.** The [`fire` command](/cli) with its first commands, the [state on disk](/state-on-disk), and a build for Windows, Linux and macOS on x86-64 and ARM64. See [Building from source](/building).
1. **Probe, knowledge base and brain — built.** Fire reads [this machine](/machine-probe), syncs and checks the signed [knowledge base](/knowledge-base), works out the machine's hardware class from the knowledge base's own rules, and lists the [brains](/brains) it can run here. See the [`fire` command](/cli) for each of them.
2. **A plan, and nothing else — built.** [`fire plan`](/cli#fire-plan) prints what Fire would set up — the engine, the model, the context, the estimated speed with what it rests on, every action — and changes nothing on the machine. A read-only [setup view](/setup-view) shows the same in the browser.
3. **The first path, end to end — built.** On one machine, Fire installs the engine and the model a plan names — checking every download against the signed knowledge base before it is unpacked or run — serves the model on Fire's own [local address](/model-endpoint), measures it and tunes it; `fire undo` then leaves Fire's folder as it was before, keeping only the model files it downloaded unless you ask for those to go too. Run end to end on a real machine: Windows on x86-64, on the processor.
4. **Every platform, for text — built.** The same path for Windows, Linux and macOS on x86-64 and ARM64, on the processor and on NVIDIA, AMD, Intel and Apple graphics; one card chosen of several; changes that need an administrator and restarts, when you allow them, and their undo; engines kept off the network; models ranked by quality for what they will be used for. Tested on real hardware only on Windows x86-64 so far. See [Platforms](/platforms), [Administrators and restarts](/approvals-and-restarts) and [Engines kept off the network](/confinement).
5. **The setup experience — built.** A person completes setup in the browser: `fire serve --open` opens Fire's own setup page, which plans, approves, sets up, measures and serves, step by step, at any screen width. Tested on Windows x86-64 with stand-ins for the administrator's prompt and the restart. See [How setup works](/how-setup-works) and [The setup view](/setup-view).
6. **Every model type — built.** Text, embeddings, speech-to-text, text-to-speech, images and video through one endpoint, with several engines side by side: models kept loaded or loaded when first asked for, unloaded when idle or to make room; each type planned, measured and tuned in its own figure. Run end to end on a real machine — Windows x86-64, on the processor — for text, embeddings, speech both ways and images; video and live sessions are tested against a stand-in engine so far. See [The model endpoint](/model-endpoint).
7. **Dashboard, installers and updates — built.** A [dashboard](/dashboard) of every page — what runs, what it uses, the models, the services and their logs, usage, benchmarks, settings and the sharing switch — at any screen width; an [installer and a package](/installing) for each system, signed release documents, and [updates](/updates) that are checked, applied and kept on probation, with the service per person; speeds [shared](/privacy) only once a person has seen the switch, and nothing sent while no address to send to is set. A development build is published as a pre-release on every change and installs from its signed documents. The dashboard was checked page by page on Windows x86-64 against a stand-in engine; the packages are installed and updated by the pipeline on Linux. The [desktop app](/desktop) is built with every change as a Windows installer and a Linux AppImage, for x86-64 and ARM64. Still to come: a hands-on review of the desktop app, its macOS build, which needs a Mac, and signing with the release key and the code-signing certificates.
8. **Ever One integration, hardening and release checks — in progress.** [Managed mode](/managed-mode)
   lets [Ever One](/with-ever-one) direct setup. The [release checklist](/releasing) tracks the
   remaining work, including hardware trials, evaluation of the setup brains and platform signing.
   A successful plan checks selection. Installation and inference each need their own evidence.

The order may change.

## Check an edge build without installing a model

On Windows, start with a verified [edge CLI](https://github.com/ever-co/fire/releases) and the
matching [knowledge base release](https://github.com/ever-co/fire-kb/releases). Put the KB manifest,
signature and archive together in one folder. From the Fire source checkout, use a new state folder
for each run.

```powershell
./scripts/e2e/check-edge-plan.ps1 -Fire ./fire.exe -Bundle ./kb-edge -StateDir ./try-edge
```

The check syncs the local bundle using Fire's built-in keys, verifies the files again, classifies
the machine and asks for a balanced plan with no setup brain. It stops at `REVIEW` and leaves
the state folder available for inspection. See the [CLI reference](/cli) for the individual commands.
