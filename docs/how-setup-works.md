---
title: "How setup works"
description: "The six steps of an Ever Fire setup: choose the brain, inspect the machine, choose a goal, review the recommendation, install and tune, then manage it from a dashboard."
sidebar_position: 2
---

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. Steps 2 to 5 can be run from the command line today, and each says so below. They can also be done in the browser: on the [setup view](/setup-view) a person completes setup — the approval, the step that needs an administrator, the restart, the setup as it happens, what was measured, a key, undo and planning again. That has been shown on Windows, with stand-ins for the administrator's prompt, the restart and the engine. The [dashboard](/dashboard) of step 6 is built too.

:::

Setup has six steps.

```mermaid
flowchart TD
    A[1. Choose the brain] --> B[2. Fire inspects the machine]
    B --> C[3. You choose a goal]
    C --> D[4. Fire recommends]
    D --> E[5. Install, measure, tune]
    E --> F[6. Dashboard]
    F -. the machine changes .-> B
```

## 1. Choose the brain

The brain is the model that runs setup. There are three ways to power it, and one of them is fully local. See [The brain](/brains).

## 2. Fire inspects the machine

Fire looks at the CPU, GPU, memory, disk and drivers, and at what is already installed.

A model file that is already on the machine, in another program's store or a model hub's cache, is offered in place of its download once a setup has read it: the plan says the file is adopted and asks no consent for a download, and the file is copied (or, where that is safe, linked) into Fire's store, never moved or changed. The first setup that sees such a file reads it, which can take a while for a large one, and the next plan offers it, whether that plan is made in a terminal or on the setup page. A setup that was approved keeps to what was approved: a file it reads on the way is offered next time, not swapped into the plan you agreed to.

## 3. You choose a goal

One of five:

**Fastest · Faster · Balanced · Smarter · Smartest**

The goals run from speed at one end to model capability at the other. What each goal selects on a given machine comes from the [knowledge base](/knowledge-base).

## 4. Fire recommends an engine and a model

Fire ranks the options for your goal. It shows the setup brain any reference excerpts and earlier notes first, then the machine summary, your goal and the ranked list. The first row marks Fire's recommendation. Check the model, engine and download size before you approve the plan.

The recommendation comes with an estimated speed. You may pick another model from the catalog: with `--model` on the command line, or in the setup view, on step 5 or with **Choose this one instead** on a candidate in the review. The engine follows the model: it is the one the knowledge base names for that model on this machine, and it cannot be picked on its own.

This step can be run by itself today: [`fire plan --intent balanced`](/cli#fire-plan) prints the plan — engine, model, quantisation, context, the estimated speed as a range with what it rests on, the downloads and the steps — and changes nothing. A small model may help choose, but it only ever picks among candidates Fire has already ranked and checked from the signed knowledge base; with no model at all the plan is the knowledge base's own default. When nothing meets the goal on this machine, the plan says why and which goal would be met, and does not quietly plan for another one.

The plan names the engine build that fits this machine's system and its best device, as the knowledge base states it: the processor build on Windows, Linux and macOS, on x86-64 and ARM64; the Vulkan build for an NVIDIA, AMD or Intel card on Windows and Linux; the CUDA build for an NVIDIA card on Windows and Linux when the driver is new enough, unpacked together with the archive that holds the toolkit's runtime libraries; the Metal build on Apple silicon. [Platforms](/platforms) lists every build with what it needs, and what has not been tested on real hardware yet. The estimated speed is the estimate for that build. When a model is larger than the card, the plan says how many of its layers go on the card and starts the engine with exactly that.

On a machine with more than one card the plan is made for one of them, the best one by the knowledge base's rules, and the plan names that card and how the engine is told to use it — for CUDA by the card's own identifier, for Vulkan by its place in the system's list, which Fire reads again every time it starts the engine. If the card is no longer there, the engine is not started on another one; and an engine that cannot be told which card to use is not offered on such a machine, rather than spread over every card.

## 5. It installs, measures and tunes

Fire shows every step and every decision, and asks when it needs you: in the browser, the [setup view](/setup-view) lays the setup out as ten steps, each one a card you can open; in a terminal, `fire setup` prints each line and asks there. Risky steps on your own PC ask first — see [Principles](/principles).

The installing half of this step can be done in the browser — `fire serve --open` opens the setup view — or run from the command line. While `fire serve` holds the state root, `fire setup` hands the run to the server and prints it as the server carries it out. From the command line: [`fire setup --intent balanced`](/cli#fire-setup) makes the plan, asks you to approve it, fetches the engine and the model and checks each against what the signed knowledge base pins, starts the engine on this machine's loopback address, asks it the checks the knowledge base states — that it serves the context the plan was made for, and that the model answers a question whose answer is known, in what it says or in what it thinks before it says it — and records what is set up. A check is only ever made of the engine this setup started: one that ended, or was started again, fails the check. Then it measures the engine through Fire's own endpoint with the knowledge base's benchmark and keeps the record, and tries the settings the engine's tuning guide names, one at a time, keeping one only if it measured faster. Everything it does stays inside Fire's own folder, and every effect is recorded before it happens, so [`fire undo`](/cli#fire-undo) takes all of it back — keeping the model file unless you ask for that too. A setup that is interrupted is carried on by the next `fire setup`, from where it stopped.

On Windows, Fire recognizes a regular `.exe` file in a verified ZIP even when the publisher built the ZIP on Unix and left the execute bits unset. Fire still checks the exact program named by the recipe against its unpacked file list and SHA-256 digest. If an earlier setup stopped because the program was marked as data, use [undo](/cli#fire-undo) for that setup and start a fresh one. Editing the unpacked file list would invalidate the installation.

A setup of several kinds of model (`fire setup --slots text,embeddings,stt,tts,image`) measures each as it will be served. The models kept loaded are measured with each other loaded; each model loaded only when it is asked for is loaded through Fire's endpoint, measured, and let go again, so its record states the wait a person has for it, and before the setup ends one request for each of them shows that asking loads it. Each kind is measured by its own figure, through the same route a program of yours would use: tokens per second for embeddings and reranking, the time per second of a recording for a transcription, the time per second of speech produced and the time to its first sound, the seconds an image takes, and a video as a job that is read until it is done and then deleted. A recording or an image a benchmark sends is a file of the signed knowledge base, checked against its pin, and nothing of a prompt or an answer is kept. A tuning of such a model keeps the setting that made its own figure better — a faster image is a smaller number — and the machine's calibration remembers each figure by its kind.

A program a recipe runs to check an install may write only inside its own working folder and opens no network connection: on Linux the kernel's Landlock rules hold it, on macOS a sandbox profile, and on Windows it runs at low integrity, which keeps its writes in its folder (its network is not confined there). The engine Fire starts is kept off the network unless its definition says it needs it, and [`fire status`](/cli#fire-status) shows what holds it. Each step's record says what was applied, and says plainly when a system could not apply it. [Engines kept off the network](/confinement) has the details for each system.

Some machines need more than Fire's own folder: a runtime library from the system, a setting, a restart. None of that is planned unless you allow it with `--max-class` — until then the plan takes a way that needs none, and says what the grant would change. With it, each such step says why it needs an administrator, the system itself asks for one, step by step (Fire never sees a password), a setting in your own profile is made as you, and when a step needs the computer to restart the setup waits, says so, and carries on after the restart. `fire undo` takes those changes back too. See [Administrators and restarts](/approvals-and-restarts).

Where the knowledge base runs a step in a container, Fire uses the container runtime the machine already has (Docker or Podman, found at the place its maker installs it), pulls the image only by the exact digest the knowledge base pins, gives the container no network unless it publishes a port — and then only on the loopback address — and only the folders of Fire's the step names; a container it keeps, and an image it pulled, are taken back by `fire undo`. A machine without a runtime is never asked to get one: such a step is not planned there. An engine that runs as a container is started on Linux only: on Windows and macOS a container runs inside a machine the runtime manages (see [Engines kept off the network](/confinement#an-engine-that-runs-as-a-container)).

On Linux, keeping your own services running after you sign out ("lingering") is a change for the whole machine's policy, so it is planned only when you allow `--max-class S3`. Fire first makes it as you, asking nobody; only where the system lets an administrator alone change it does the system ask for one. `fire undo` turns it off again the same way, and only when it was off before. Where a recipe says why a step needs an administrator, the plan prints its reason beside the step.

## 6. A dashboard takes over

After setup, a dashboard manages local models, services and GPU status. See [The dashboard](/dashboard).

## Run it again

Re-run setup any time the machine changes.

Fire notices a changed machine itself. While `fire serve` runs, it compares the hardware with what the models in use were planned for; when the hardware or a driver has changed, the page opens on Setup at its last step, says so (`PROFILE_CHANGED`) and offers **Plan again for this machine**, and the dashboard raises the same as an alert.
