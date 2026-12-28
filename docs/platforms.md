---
title: "Platforms"
description: "Where Ever Fire runs and what it sets up there: Windows, Linux and macOS on x86-64 and ARM64, the processor and NVIDIA, AMD, Intel and Apple graphics. What each needs from the system, how one card of several is chosen, and what has not been tested on real hardware yet."
sidebar_position: 10
---

Ever Fire is built for Windows, Linux and macOS, each on x86-64 and ARM64, and sets up text models on the processor or on a graphics card, and [other kinds of model](#other-kinds-of-model) beside them. This page says what runs where, what each needs from your system, and — plainly — what has been run on a real machine and what has not.

:::note[Status: in development]

Every change is built for all six targets. So far one of them has set up and served models on a real machine: Windows on x86-64, on the processor. Everything else on this page is built and checked by tests that read recorded and written machine descriptions, and is **not yet tested on real hardware**. Each line below says which.

:::

## Where `fire` itself runs

| System | x86-64 | ARM64 |
|---|---|---|
| Windows 10 22H2 or Windows 11 | runs: on the processor, a model set up, served, measured and undone on a real machine, and models of five kinds set up and served there ([below](#other-kinds-of-model)). Tuning has run there on a real engine once: it tried one setting of the text engine, which measured slower, so it kept none | built; not yet tested on real hardware |
| Linux with glibc 2.35 or newer | runs in the build pipeline: the tests, including a setup carried out against a stand-in for the engine; no real engine has run on Linux yet | built; not yet tested on real hardware |
| macOS 14 or newer | built; not yet tested on real hardware | built; not yet tested on real hardware |

`fire-helper`, the small program that carries out the changes that need an administrator, is built for the same six targets. See [Administrators and restarts](/approvals-and-restarts).

## What Fire sets up on each

Which build of an engine a machine gets is the [knowledge base](/knowledge-base)'s decision, not Fire's: the signed recipes say which archive fits which system, processor and card, and what each needs. [`fire plan`](/cli#fire-plan) names the build it chose for your machine — each step line ends with `(variant …)` — and when no build fits, it says so (`VARIANT_NONE`) and exits 10. The line names the build that came nearest — the one that misses the fewest of its conditions — and the first condition it misses, with your machine's value and what the build asks: `windows-x64-vulkan: gpus[best].driver.vulkan_api 1.1.130 < 1.2` says the graphics driver's Vulkan version is below the build's floor, and `… not reported` that the probe could not read it.

With the knowledge base as it is today, text models run on llama.cpp, in these builds:

| System | The model runs on | Build | Needs | State |
|---|---|---|---|---|
| Windows x86-64 | the processor | processor | the Visual C++ runtime | set up end to end on a real machine |
| Windows x86-64 | an NVIDIA, AMD or Intel card | Vulkan | the card's driver, which installs the Vulkan loader; the Visual C++ runtime | not yet tested on real hardware |
| Windows x86-64 | an NVIDIA card of compute capability 7.5 or newer | CUDA 13, from two archives | a driver for CUDA 13.5 or newer; the Visual C++ runtime | not yet tested on real hardware |
| Windows x86-64 | an NVIDIA card of compute capability 5.0 to 7.4 | CUDA 12, from two archives | a driver for CUDA 12.4 or newer; the Visual C++ runtime | not yet tested on real hardware |
| Windows ARM64 | a processor with the 8-bit matrix instructions (`i8mm`) | processor | the Visual C++ runtime | not yet tested on real hardware |
| Linux x86-64 | the processor | processor | glibc 2.34 or newer | not yet tested on real hardware |
| Linux x86-64 | an NVIDIA, AMD or Intel card | Vulkan | glibc 2.34 or newer; the system's Vulkan loader (`libvulkan.so.1`) and the card's Vulkan driver | not yet tested on real hardware |
| Linux x86-64 | an NVIDIA card of compute capability 7.5 or newer | CUDA 13, from two archives | glibc 2.39 or newer; a driver for CUDA 13.5 or newer | not yet tested on real hardware |
| Linux x86-64 | an NVIDIA card of compute capability 5.0 to 12.0 | CUDA 12, from two archives | glibc 2.39 or newer; a driver for CUDA 12.8 or newer | not yet tested on real hardware |
| Linux ARM64 | the processor | processor | glibc 2.38 or newer | not yet tested on real hardware |
| Linux ARM64 | an NVIDIA, AMD or Intel card | Vulkan | glibc 2.38 or newer; the system's Vulkan loader and the card's Vulkan driver | not yet tested on real hardware |
| Linux ARM64 | an NVIDIA card of compute capability 7.5 or newer | CUDA 13, from two archives | glibc 2.39 or newer; a driver for CUDA 13.5 or newer | not yet tested on real hardware |
| macOS on Apple silicon | the graphics processor | Metal | macOS 13.3 or newer | not yet tested on real hardware |
| macOS on Intel | the processor | processor | macOS 13.3 or newer | not yet tested on real hardware |

How to read it:

- **`fire` sets the floor too.** Fire itself needs glibc 2.35 and macOS 14, so on Linux and macOS those are the lowest versions in practice, whatever a build would accept. The pipeline installs the Linux packages with each distribution's own tool on every change: the `.deb` by `apt` on Ubuntu 22.04, Ubuntu 24.04 and Debian 12, the `.rpm` by `dnf` on Fedora 45 and Rocky Linux 9. Rocky Linux 9 has glibc 2.34, one below the floor: there the package installs and `fire` ran in that test. That is what was seen for this build, not a promise — the floor is 2.35.
- **Where two builds apply, the knowledge base orders them.** A CUDA build comes before Vulkan for an NVIDIA card, and CUDA 13 before CUDA 12 where a card and its driver could run either.
- **A CUDA build comes from two archives** — the engine and the toolkit's runtime libraries — which Fire unpacks into one folder as one step, each checked against the size and SHA-256 the release pins.
- **AMD and Intel cards run through Vulkan.** The vendors' own compute builds are not offered: their libraries are not in the published archives.
- **A card build is chosen only when the probe saw the card through that backend.** If the class rules pick a card that no build can use, the plan says so (`VARIANT_NONE`) rather than quietly running on the processor.
- **Two system runtimes are not in any archive.** Every Windows build loads the Visual C++ runtime from the system, and every Linux Vulkan build the system's Vulkan loader. The probe reads whether each is there (see [What the probe reads](/machine-probe)). Where one is missing, a twin of the build installs it first — Microsoft's redistributable on Windows; the distribution's own package on Ubuntu 22.04, 24.04 and 26.04, Debian 12 and 13, and Fedora 44 and 45 — and that needs an administrator. Without `--max-class S3` the twin is not planned: on Windows the plan takes the plain build and names the variant the grant would select; on Linux, where the plain Vulkan build needs the loader, no build is selected, and the plan says so with `CLASS_NOT_ALLOWED`, naming the twin and the grant that would select it (`A grant of S3 selects …`). See [Administrators and restarts](/approvals-and-restarts). An undo leaves the Visual C++ runtime in place, because other programs come to rely on it.
- **Without them the install stops early.** A machine that lacks a runtime and gets the plain build fails the install's first check of the program — before the model is fetched — and the run says which check failed.
- **An ARM64 Windows processor must have the 8-bit matrix instructions.** The one archive for it is built to use them, and would stop at its first calculation on an older processor; where the probe cannot tell, the build is not offered.
- **Each build is proven where it lands.** The last check of every install lists the engine's devices, and a card build must list a device of its own backend. A backend library that fails to load is skipped by the engine without an error, so without this check a card build could end up running on the processor.

### Other kinds of model

Text is one kind of model of several. Which engine serves each kind, and which build of it a machine gets, is again the knowledge base's decision.

On a real machine — Windows on x86-64, on the processor — a setup of text, embeddings, speech to text, text to speech and images (`fire setup --slots text,embeddings,stt,tts,image`) installed each engine, checked it, measured it and served it through [the model endpoint](/model-endpoint). Text, embeddings and text to speech ran on llama.cpp, speech to text on whisper.cpp, and images on stable-diffusion.cpp. Two limits showed there. The image benchmark gave no figure: one image at the benchmark's size takes that processor far longer than a benchmark request may. And the knowledge base had nothing to tune for any kind but text.

Video and realtime sessions have run only against a stand-in for the engine: a processor cannot make a video in a test's time, and the knowledge base's release had no realtime engine that runs on a processor. None of these kinds has run on a graphics card, on Linux or on macOS yet.

## A machine with more than one card

A plan is for one card: by default the best one by the knowledge base's class rules — [`fire kb class`](/cli#fire-kb-class) shows it as **best device**. To plan for another, name it with `--device` on [`fire plan`](/cli#fire-plan) or [`fire setup`](/cli#fire-setup), by the id [`fire probe`](/cli#fire-probe) gives it:

```text
fire plan --intent balanced --device gpu:pci:0000:c1:00.0   # the second card
fire plan --intent balanced --device cpu                    # the processor, though there is a card
```

Everything is then worked out for that device: the memory a model may use on it, the build — one the probe saw that card through — and the card the engine is told to use. The plan's first line names it, and a setup carried on keeps it. An id the machine does not have is refused with the ones it has; so is a card the class rules count as none a model runs on, such as built-in graphics with too little memory of its own. A card that no build can use, or that no model fits, is the plan's own answer — `VARIANT_NONE`, or a slot left undecided — and never a quiet move to another device. In the [setup view](/setup-view), the machine's step lists each device a model can run on, marks the one the class rules choose, and lets you pick another.

The plan names that card and how the engine is told to use it: a CUDA build by the card's own identifier, a Vulkan build by its place in the system's list of devices, which Fire reads again, in a separate process, every time it starts the engine. A machine with one card, or a plan on the processor, names no card: the engine uses the one there is.

On Linux, a Vulkan build planned before the Vulkan loader is installed — the plan's own first step installs it — cannot know the card's Vulkan id yet, because only the loader reports it. The plan then names the card by its bus address (`found by its bus address 0000:41:00.0 at every start`), and each start finds the card at that address in the loader's list.

Two codes belong to this:

| Code | When | What happens |
|---|---|---|
| `DEVICE_NOT_SELECTABLE` | while planning | the engine's definition gives no way to name one card for this build, so the engine would number and use every card it sees. The build is not offered, before anything is fetched; the plan is incomplete and `fire plan` exits 10 |
| `DEVICE_NOT_FOUND` | when the engine starts | the card the plan was made for is no longer among those the machine lists — taken out, switched off, or renumbered by a driver change; or, for a card named by its bus address, the Vulkan loader is still not there or lists no device at that address. The engine is not started on another card; the start fails with exit code 50. Plan again with `fire plan` |

None of this has run on a real machine with two cards yet.

## See what your machine gets

```text
fire probe                     # the facts: system, processor, every card, the libraries found
fire kb class                  # what the knowledge base makes of them: the family, the best device
fire plan --intent balanced    # the build, the card, and every step
```

[What the probe reads](/machine-probe) lists every fact; a fact it could not read on your system is listed with the reason, not left out.
