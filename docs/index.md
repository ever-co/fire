---
slug: /
title: "Ever Fire"
description: "Ever Fire makes one machine run AI inference the best possible way: a setup agent inspects the hardware, then installs, benchmarks and tunes the engine and models that fit."
sidebar_position: 1
---

**Ever Fire™** makes one machine run AI inference the best possible way.

A setup agent inspects the hardware, reads an open Markdown knowledge base, then installs, benchmarks and tunes the engine and models that fit.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet: Ever Fire is built and tested for every change. These pages describe what the build does today; what is planned is marked as planned, what has not run on real hardware yet says so, and a detail that is not decided yet is marked "to be defined".

:::

## What it does

- **Inspects the machine.** CPU, GPU, memory, disk, drivers, and what is already installed.
- **Reads the knowledge base.** What to install on which machine is written down as articles and recipes, not built into the program. See [Knowledge base](/knowledge-base).
- **Installs, benchmarks and tunes.** You choose a goal — Fastest · Faster · Balanced · Smarter · Smartest — and Fire sets up the engine and models that fit it. See [How setup works](/how-setup-works).
- **Serves the models.** One [local address](/model-endpoint) for every model type, with keys of its own.
- **Keeps it running.** A [dashboard](/dashboard) shows the models served, the engines and the machine, and starts and stops them; a [desktop app](/desktop) puts it in a window; Fire [updates itself](/updates) from signed releases.

## What it does not need

No cloud and no subscription are ever required. Setup can be powered by a small local model. See [The brain](/brains).

## Read next

- [How setup works](/how-setup-works) — the six steps.
- [The brain](/brains) — the three ways to power setup.
- [Principles](/principles) — the rules Fire is built on.
- [Scope](/scope) — model types, platforms and hardware; [Platforms](/platforms) — what runs where today.
- [Models and estimates](/models-and-estimates) — how Fire decides what fits and how fast it will be.
- [With Ever One](/with-ever-one) — Fire as an inference node.
- [Privacy](/privacy) — what leaves the machine.
- [The fire command](/cli), [The local API](/local-api), [The setup view](/setup-view), [The dashboard](/dashboard) and [State on disk](/state-on-disk) — what works today; [Administrators and restarts](/approvals-and-restarts), [Engines kept off the network](/confinement) and [Reason codes](/reason-codes) for the details.
- [Installing](/installing) and [Releases, updates and the service](/updates) — how Fire is installed, updated and removed.
- [Fire Live](/live-usb), [USB creator](/usb-creator) and [local setup on USB](/live-brain) cover the portable development image.
- [Security](/security) — the threats and the controls against them.
- [Building from source](/building), [Releasing](/releasing), [Open source](/open-source) and [Warranty and liability](/warranty).
