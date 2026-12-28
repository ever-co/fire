---
title: "What the probe reads"
description: "Every fact Ever Fire reads about your machine, what it never reads, the two depths, the quick measurements, and why it needs no administrator rights."
sidebar_position: 10
---

Before Fire can set anything up, it has to know what your machine is. That is the **probe**: a read-only pass
over the hardware and the operating system, plus a short look at the model files you may already have.

This page is the whole list. It is here because the promise matters more than the feature: if Fire is going to
look at your machine, you should be able to read exactly what it looks at — and what it refuses to.

:::note[Status: in development]

The probe is built and `fire probe` works. Some facts are not read yet on some systems; the probe says which,
rather than leaving them out. See [What is not read yet](#what-is-not-read-yet).

:::

## The promise

- **It reads. It never changes anything.** No installs, no settings, no drivers, no services.
- **It never asks for administrator rights.** A fact that would need them is reported as "needs administrator
  rights" and left alone.
- **It writes one file, and only when it has to.** A full probe measures your disk, and if there is no large
  file on the volume to read, it writes one temporary file and deletes it before it finishes. Nothing else is
  written unless you ask for it with `--out` or `--save`.
- **Nothing leaves your machine.** The probe makes no network request of any kind, at either depth.
- **It asks your graphics drivers, and only the ones already there.** The probe opens the libraries your
  graphics drivers installed — the Vulkan loader, NVIDIA's management library, Intel's Level Zero, AMD's ROCm
  management library, and on a Mac the system's own Metal — from the system's own folders only, never from a folder a program could
  drop a file into. A library that is not installed is simply a fact in the result. Nothing is allocated on a
  graphics card, and no device is opened for work — unless you ask for the
  [allocation test](#the-two-depths), which is off.

## What it reads

| About | Facts |
|---|---|
| Operating system | family, version, build, architecture, kernel, distribution, and on Linux the C library and its version; whether this is a virtual machine, whether a hypervisor is present, whether it is a rented cloud machine and whose; whether you are inside a container or a Windows Subsystem for Linux guest, and on Windows the names of the guests you have registered — read from your registry, never by starting the subsystem; secure boot; which boot this is (the kernel's boot identifier on Linux, the time the machine started on Windows and macOS), so that a setup waiting for a restart can tell that one happened; which package managers and container runtimes are installed — by kind, looked for only at the places their makers install them, never by searching or starting them; whether the Visual C++ runtime (Windows), the Vulkan loader (Windows, Linux) and AMD's ROCm runtime (Linux) are there, and their versions; on Linux whether you are in the `render` and `video` groups and may open AMD's compute device — asked without opening it; on Windows whether a code-integrity policy or Smart App Control would refuse a program its publisher did not sign |
| Processor | vendor, the model name the processor gives for itself, socket count, performance and efficiency core counts, logical processors, instruction sets, cache sizes, memory nodes |
| Memory | total, the memory the firmware lists as installed and how much of it the system does not count (on Linux only where the firmware's table is readable, which on most systems means the administrator), available now, swap, how far committed memory may grow and how much is committed, on Windows and a Mac how pressed for memory the system says it is, on Linux how much of the recent time programs waited for memory, the kind of memory modules, their speed and width, how many there are, whether the graphics processor shares them |
| Graphics | one entry per device: vendor, name, discrete or integrated, memory total and free, shared memory, each memory heap with the budget the driver gives a program, driver version and date, the Vulkan version the driver offers, the kernel module on Linux, on Windows how the driver package is built (DCH or Standard) and whether it carries the card maker's name, the computer maker's or Microsoft's, compute capability, link generation and width, power limit, whether it drives a display, direct links to other graphics processors, which backends enumerated it; on NVIDIA cards whether compute is allowed and whether the card is split into partitions; which programs are using the card right now, and how much of its memory each holds — by process id and program name, never a path — from the vendor's library, the system's graphics counters on Windows or the kernel's statistics on Linux, or that the probe could not see (on a Mac it cannot); on a Mac with two graphics processors, each of them; the identifiers an engine's own device list can be matched by (read in a separate process: a graphics driver or an overlay that crashes there cannot take Fire down with it) |
| Accelerators | neural-processing units, where the system lists them |
| Storage | one entry per volume Fire cares about: mount point, file system, size, free space, solid-state or spinning, and what Fire keeps on it |
| Power | laptop, desktop or server; mains power or battery; battery level; battery-saver mode; power plan; whether the machine is being held back by heat |
| Network | whether there is a route out (not whether a particular site answers), whether you marked the connection as metered, whether a proxy is configured — all read from the system, with **no request made** |
| What is already installed | the engines and model stores that a knowledge-base list names, and the model files in them, read from each file's header; the shared libraries the knowledge base's release names (`found.libraries`, and `found.libraries_missing` for the ones not there), looked for by file name in the folders the system's loader uses — nothing is opened or loaded |

Every fact carries where it came from and how much it can be trusted, and **every fact the probe could not read
is listed with the reason**. `fire probe --json` shows both.

Two readings are worth knowing by name. **Who is using a card right now** is `gpus[].processes`: a process id
and a program name each, never a path, with the memory each holds where the system says. An empty list means
none; `null` means the probe could not see it, and the list of unknown facts says why. **How pressed for memory
the machine is** is the system's own word on Windows and macOS (`memory.pressure`: `normal`, `warning` or
`critical`), and on Linux the share of the last ten seconds and of the last minute in which programs waited for
memory (`memory.stall`). Both move from one moment to the next, like free memory.

**A machine with one pool of memory** says so in `memory.unified`: Apple silicon, and the NVIDIA GB10 in the DGX
Spark and its partner boxes. Its graphics processor is `integrated`, has no memory of its own, and lists the
system's memory as `shared_memory_bytes`.

**Whether Windows will run an engine nobody signed** is `os.code_integrity`: `user_mode` is `off`, `audit` or
`enforced` — an organisation's application-control policy, Smart App Control turned on and S mode all enforce
— and `smart_app_control` is `off`, `evaluation` or `on` where your Windows has the setting. Many engines are
programs their projects do not sign, and an enforced policy refuses them at their first start. The probe only
reports it; what to do is the knowledge base's. If you consider turning Smart App Control off, know that Windows
turns it on again only by being reinstalled.

## What it never reads

These have no field in the document at all, so no future version can quietly start collecting them:

- your computer's name or your user name;
- serial numbers of the machine, the disks or anything else;
- network addresses — no MAC address, no IP address;
- the full path of anything in your home folder: paths are stored as `~/…`;
- the contents of any model file beyond its header, and **never** the contents of a file that would have to be
  executed to be read;
- the name or model of your laptop;
- anything at all from a cloud provider's metadata service: those endpoints can hand out credentials, and Fire
  does not call them. Whether you are on a rented machine is read from your own firmware.

The firmware's manufacturer and product strings **are** read, for one question only — "is this a virtual
machine, or a rented one, and whose" — and only the answer is kept. The strings themselves are discarded.

## The two depths

```text
$ fire probe          # facts only, well under a second
$ fire probe --full   # adds the quick measurements, about fifteen seconds
```

A fast probe is enough to decide whether your machine can run the small model that drives setup. A full probe
adds measurements, because measured numbers beat guessed ones:

| Measurement | What it does |
|---|---|
| Memory bandwidth | reads a large buffer, single-threaded and then across the processor, best of three. On the processor, generation speed is bounded by this |
| Disk, sequential | reads a large file on the volume that holds your models, in one-mebibyte blocks, with the page cache out of the way — otherwise it would measure your memory |
| Disk, random | the same file, in small reads at random places, which is what matters when a model is larger than memory |
| Graphics memory budget | reads the memory each device reports twice, a moment apart, to check the number is real and moving |

A fifth measurement exists and is **off**: proving a graphics card's memory budget by allocating a share of it
for about a second. It takes graphics memory away from everything else you have open while it runs — a program
using the card may fail meanwhile — so Fire runs it only when you ask, with the share you name, and asks once
more before it starts:

```text
$ fire probe --full --gpu-allocation 80          # up to 80 per cent of each card's free memory
$ fire probe --full --gpu-allocation 80 --yes    # the same, answered yes, for a run with no terminal
```

Without a terminal and without `--yes` it is refused before anything is read; at the question, anything but
`y` or `yes` probes without the test. What it allocated is a measurement of its own in the document, beside the
others.

Each measurement records the power state it was taken in, because a benchmark on battery is not comparable with
one on mains power. If the measured bandwidth comes out below half of what the memory should be able to do,
the profile says so — single-channel memory, a power-saving mode and a virtual machine all look like that.

**Measure on a quiet machine.** A measurement is one moment of one machine. Taking the best of three passes
removes a short disturbance, not a machine that is busy with something else: the same computer read between
6.5 and 12 gigabytes per second within minutes while other programs were using every core. A plan's speed is
built on this number, so a profile measured under load gives a plan that is too cautious.

**Each measurement can say how busy the machine was while it ran.** Beside its number, a measurement carries
`load`: over the measurement's own time, how much of the processor was in use (`cpu_busy_percent`), how much
of that was *other* programs (`cpu_other_percent` — the probe's own work is taken out), and how much memory
was free (`memory_available_bytes`). Percentages are of all logical processors, 0 to 100. There is no field
that says "busy": where a reading stops being trustworthy is a threshold in the knowledge base, not a number
in Fire. A measurement with no `load` was not sampled — that is not the same as an idle machine. `fire probe
--full` fills the field. The estimate does not read it yet: until it does, read a speed estimate as a floor.

## What the probe does not decide

The probe reports facts. It never says a machine is too small, a driver too old or a backend unusable. Those
are decisions, and decisions live in the [knowledge base](/knowledge-base), which is reviewed, signed and
updated far more often than Fire itself. The same document is what the knowledge base reads to make them.

So you will not find a verdict anywhere in `fire probe` output — on purpose.

## What is not read yet

The probe says so itself: every fact it cannot read on your system is listed in the document with a reason such
as "not implemented on this platform yet", "needs administrator rights" or "the library is not installed".
Today the largest gaps are AMD's `gfx` target on Windows (the knowledge base maps it from the card's PCI
identifier), accelerators on a Mac, and the memory's type, speed and installed size on Linux — read only where
the firmware's table is readable, because reading it on most systems would mean asking you for a password, which
the probe will not do for a fact this small.

## Where the result goes

Nowhere, unless you ask:

```text
$ fire probe --json              # print the document
$ fire probe --out machine.json  # also write it to a file
$ fire probe --save              # also keep it in Fire's own folder
```

`--save` writes it to `machine/profile.json` under the [state root](/state-on-disk) and keeps the last twenty
captures beside it, so a change in your machine can be seen after the fact. See
[The fire command](/cli) for the flags and the exit codes, and [Privacy](/privacy) for what is shared.
