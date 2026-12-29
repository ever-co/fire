---
title: "Models and estimates"
description: "How Ever Fire decides which model fits your machine, at what context, and how fast it expects it to be — and why every speed it shows is a range with a stated source."
sidebar_position: 16
---

Before Fire downloads anything it tells you which model it would run, how much context that model would have,
and how fast it expects it to be. This page explains where those three answers come from, and why none of them is
a guess dressed up as a fact.

:::note[Status: in development]

The catalog, the memory plan, the speed estimate and the ranking described here are built, and so is
`fire plan`, which prints them. `fire setup` benchmarks what it sets up, calibrates the next estimate with
it, and tunes the engine's settings. On a real machine — Windows on x86-64, on the processor — real engines
for text, embeddings, speech both ways and images have been measured, though the image benchmark gave no
figure there: one image took that processor longer than a benchmark request may. Tuning has run there once
on a real engine: it tried one setting of the text engine, the number of processor threads, which measured
slower, so it stopped and kept none (`STOPPED_NO_GAIN`); the knowledge base had nothing to tune for the other
kinds.

:::

## Nothing about models is built into Fire

Fire's program knows no model, no engine, no quantisation and no number about any of them. All of it comes from
the [knowledge base](/knowledge-base): a signed, versioned set of files that Fire verifies before it reads a
word. That includes:

- **the catalog** — which models exist, which files each can be run from, how large each file is, its licence,
  and how its layers keep a conversation in memory;
- **the policy** — what each of the five goals means as numbers, how much memory must stay free, and the order
  of the quantisation labels from best to smallest;
- **the prior table** — how fast machines of a kind have been measured to read a model.

So when a number turns out to be wrong it is corrected in the knowledge base, for everyone, without a new version
of Fire. A test in Fire's own code fails if a margin, a threshold or a model's name ever appears there.

## Does it fit?

For each model file, Fire adds up what it would hold in memory:

| Part | Where the figure comes from |
|---|---|
| The weights | the file's exact size, from its pinned entry — never estimated from a parameter count |
| The context cache | the model's own layer list. Layers differ: some keep every token, some only a recent window, some a fixed state. Fire sums them group by group, because treating every layer alike overstates current models several times over |
| The engine's own working memory | the engine's entry in the knowledge base, part by part, each with what it rests on: the engine's own documentation, or a proposal that says so |
| A margin | the knowledge base's policy: memory that must stay free on each device, stated separately for each place a model can sit: a graphics card's own memory, memory a card shares with the system, the processor, and main memory beside a card |

It compares that with what your machine may give a model — a figure the knowledge base's rules derive from what
the [probe](/machine-probe) found free at that moment, not from what is installed.

That figure already leaves room for the rest of your desktop. On a machine that runs models on its processor,
or on graphics that share the system's memory, the rules keep that room out of free memory first, and the plan
then uses what remains without keeping the same room a second time. A plan carries both numbers — what the machine may give a model and the margin taken from
it — so a margin of nought is there as a stated decision and not as an omission.

Where the rules take that room out of what is free in memory the processor and the graphics processor share, the
plan states it, and Fire looks again every time it starts the engine: if the model would no longer leave that room,
the engine is [not started](/cli) and the message says how much to free.

**Context is an outcome of fit.** Each goal reserves a working context first. A model that cannot hold it does not
fit. One that can is then given the largest context it holds, up to the length the model was built for.

Where a graphics card is too small for a model, Fire also tries putting as many layers on the card as fit and
the rest in main memory. That runs, and more slowly; the estimate says so.

**How full it is.** Each device of a plan says what share of the memory a model may use there is held — by this
model and by what the plan's other models already hold there — and a word for it from the knowledge base's
thresholds: **room**, **snug** or **tight** today (under 70 %, under 90 %, and the rest; the knowledge base sets
the bounds and may change them). The word changes no ranking: the margin is already kept before the share is
taken. A release that states no words gives the share alone, and so does a word this Fire has none for.

**A build that runs on the processor.** Some engines offer a machine only a processor build — speech-to-text on a
Windows machine whose card has no build of its own, for example. Such a candidate is planned where it runs: in
main memory, with the processor's margin and the processor's speed entry, and its plan says it runs on the
processor, even on a machine whose best device is a graphics card.

**Reading the memory lines in `fire plan`.** Start with the usable amount on each device. Fire has
already set aside the margin labelled *kept free*. For example, a 12 GiB budget with a 2 GiB margin
leaves 10 GiB usable. If this model needs 7 GiB and other slots hold 2 GiB, only 1 GiB is spare.
The allocation line shows where this model's share goes. Weights stay loaded, the context cache
depends on the requested tokens and attention layout, and some layers keep fixed state instead.
Working sets and engine buffers are listed separately when known. A warning about unknown buffers
means they still need space when the engine starts.

If the cache takes most of the space, try a shorter context and check the new plan. If the weights
dominate, a smaller file may help more. On a split plan, check the device with the least spare room.
Count shared graphics and system memory only once. The figures describe a plan. A long prompt on
the target machine is a better check of peak use than starting an empty chat.

## What a measurement records

A number measured on a machine is only as good as the moment it was taken in. So a measurement now carries
that moment: beside each quick measurement of the machine, the share of the processor that other programs
were using and the memory that was free while it ran. Nothing in Fire calls a figure "busy" — the
knowledge base states what a measurement needs of the machine, and a reading that does not meet it is kept
and marked rather than thrown away or trusted.

A plan also states what its memory figure is for: the context of **one** sequence, and how many sequences
are served at once. An engine is started with both, so the memory a plan promised is the memory the engine
is asked to hold. What the engine keeps for each sequence — its fixed state, its saved copies, one row of
output values — is counted for each; the cache of the layers that read the whole context is shared. Where
the knowledge base states it, the extra room the engine keeps in each sliding-window cache is counted too.

## What a benchmark records

After a model is set up, Fire can measure it the way any program would use it: through its own endpoint,
with the key of the run, sending the benchmark the knowledge base describes. What it keeps is in
`bench/results.jsonl`, one record per benchmark, added to and never rewritten:

- **which machine** measured it. New records carry the local installation's `machine_id` even
  outside a setup run. Fire treats older records without that field as local. The id stays
  out of the [anonymous results](/privacy) sent to the knowledge base.
- **three kinds of figure, kept apart** — what Fire's client measured (the time to the first byte of an
  answer, and how long the answer took to arrive), what the engine itself counted (the tokens of the prompt
  and of the answer), and what the endpoint timed (how long a request waited, how many were being served);
- **a speed only where there is a count**: Fire counts no token itself, so an engine that reports none has
  a time to its first token and no tokens per second — absent, with the reason, never estimated;
- **what the machine was doing**, and whether that meets what the benchmark requires of a machine. A
  measurement taken on a busy machine is kept and marked; it does not replace an estimate;
- **whether the engine drafted tokens ahead**, with which method and which file, where the knowledge base says
  how that engine is started. How much drafting gains depends on the text, so a speed measured with it is not
  compared with one measured without. A record that says nothing of it does not know;
- **no word of what was asked or answered**: a record is counts and times.

**A measurement changes the next estimate.** What a benchmark measured on this machine is kept in
`machine/calibration.json`: for an engine on the devices it ran on, how much faster or slower it was than
the estimate, and what the engine held in memory beyond what its plan stated. A setup writes it right after
its benchmark, and `fire undo` takes it back with the rest of the run. The next plan — `fire plan`, or the
next `fire setup` — shows a **calibrated** speed — the estimate taken that many times, with a note saying
from how many benchmarks — and plans the engine's own memory from what was seen instead of the knowledge
base's proposal. A benchmark taken while the machine was busy changes nothing, and neither does one of
another machine.

**A busy machine does not fail a setup.** When the machine was not as the benchmark requires — on battery,
or busy with other work — or that could not be told, the benchmark still runs and is kept, marked. Its figures
change no estimate, choose no setting and are shared with nobody, and the setup goes on to the end as it
would have: the plan's estimate stands as it was. The setup view says how many measurements count for nothing
and why.

**Tuning tries the engine's settings one at a time**, inside a time the knowledge base states (300 seconds
unless an engine's own tuning guide says otherwise; with neither, nothing is tuned and the run says so).
The settings are the ones the engine's tuning guide names that its recipe can start it with — the others
are left out, and the run names them with a [code](/reason-codes#why-a-setting-was-not-tried) — with the values
the guide states, or that it asks Fire to work out from this machine, such as its counts of physical cores.
Fire knows none of these settings itself: the guide says which of them may change the model's answers, what
each value does to the memory the plan counts, and when a setting applies. Settings that leave the answers as
they are come first; one that may change them is tried only where the guide says so and with a check of a
known answer, asked of the engine before it is measured and at every later start. Each setting is tried on
top of the best found so far, and a value that gains too little ends that setting, not the tuning. A
setting that would hold more than the plan leaves to spare is never started. Each one tried is one start of
the engine with it, the engine's own proof, and the benchmark; it is kept only if it measured faster than the
plan's own on a quiet machine. Every setting tried, with what it measured or why it failed, is kept in the
run's `tuning.json`. If the time ends in the middle of a setting, what was finished stands. What a tuning kept
is remembered in `machine/tuned.json`: the next setup on the same machine and drivers, with the same engine
build, model file and settings to try, measures only the settings that were kept, one start each, and keeps
them only if they still beat the plan's own. The setting kept is
written into the engine's record before it is started with it, the checks of the plan are asked of it, and
`active.json` names it, so that `fire serve` starts the engine exactly as it was measured; `fire undo` puts
the record back.

## How fast?

Generating text is limited by how fast memory can be read: every token passes through the model's weights once.
So the estimate is the bytes read per token, divided by the read speed a machine like yours achieves.

That read speed is the part nobody can know before running anything, and Fire does not pretend to. Every speed
it shows is:

- **a range**, low to high, never a single number;
- with its **evidence level**. Before anything is installed that level is `prior`: pooled results from other
  machines of the same kind. After the engine is installed a short measurement replaces it, and after a benchmark
  your machine's own result does;
- with **what it rests on**: the knowledge base entry it came from and how many measured results stand behind it.

Some entries rest on dozens of measurements. Some are marked as a proposal with none — for a machine that runs
models on its processor, that is the case today. Fire tells you which, in the same sentence as the speed. When a
range's two ends are the same number, that means the entry has no spread yet, not that Fire is sure.

An entry the knowledge base worked out from measurements people shared in the open says so: **derived from open
community measurements**, with the number of machines behind it. Fire never shows where those measurements are
published — not in a plan, the setup view, the terminal or a log; the knowledge base keeps the citation.

**A graphics card's rated memory speed.** The knowledge base keeps a table of graphics cards and the memory speed
each card's maker rates it for, keyed by the card's PCI ids, its memory size where one id is sold with two, and
whether it is a laptop part. When your best card has a row, the summary of your machine carries that figure, and
the speed entry for such a card is a share of it (about three quarters, from twelve shared machines). A laptop part
shares a name with a desktop card and not its memory, so a laptop row answers only on a laptop, and a desktop row
never does; a machine whose form factor the probe could not tell is taken for no laptop, and `fire kb class` warns
of it. A card the table does not hold falls back to the entries grouped by memory size, as before.

**A fixed cost per token.** Memory speed alone predicts a small model too fast: each token also costs a little
time that does not shrink with the file. Where the knowledge base states that cost, a model held whole on one
device pays it as a correction around the file size the speed entries were derived at: below that size a token
costs more than its bytes, above it less, and at that size exactly the estimate is unchanged. The cost is capped at
a share of the reference file's own time on your device, so a fast card is not charged more than it could take. A
model split between a card and main memory is estimated without it. The plan names the entry and the cost it laid
on.

Each benchmark's row also says what its speeds imply for the entry it was estimated from — the read speed it
achieved, and the prompt speed scaled to the entry's reference size — with that entry's id. When rows are shared,
the knowledge base pools them by entry, one vote per kind of machine, leaving out the ones far too fast or far too
slow; once enough kinds of machine stand behind an entry, it becomes **measured** and Fire says "measured on N
machines like this one".

For the speed on a processor Fire needs your memory's measured read speed, which only the fuller probe takes:

```text
fire probe --full
```

### The other slots

Text is one of eight slots. The others are estimated the same way — a range, its level, what it rests on — each in
its own figure:

| Slot | What is planned | The figure | Better when |
|---|---|---|---|
| embeddings, rerank | weights, cache and buffers at the model's input length, which is fixed | tokens per second | larger |
| speech to text | weights, buffers and the working set the model's entry states | seconds of work per second of audio | smaller |
| text to speech | the same | seconds of work per second of audio, and the milliseconds to the first sound | smaller |
| image, video | the same, the working set at the image size (and frames) the model is served at | seconds per image, per clip | smaller |

Each figure is a row of the knowledge base's table scaled by what the row says it depends on: the model's size, and
for images and video its pixels, steps and frames. A model that does not fit whole on its device is not offered:
only a text model is split between a card and main memory. Where several slots are planned together, each is
planned in the memory the others leave (see `fire plan --slots`).

## Which one?

Fire first sets aside what cannot be offered, and then orders the rest.

**Set aside, each with its reason:**

- it does not fit, even at the goal's working context;
- its quantisation is below the lowest the goal allows for a model of that size;
- its expected speed is below the goal's floor, where the goal has one;
- its licence carries a restriction you have not switched on;
- a known problem with it applies to your machine;
- no entry in the prior table covers your device — Fire says "no prior" rather than borrowing the nearest one.

Nothing is dropped quietly. Every model file in the catalog is either in the ranking or in the list of those set
aside, and each of those says why, with the figures: how much it needed, how much there was, how far it fell
short. Each reason has a code; [Reason codes](/reason-codes#why-a-model-was-kept-out) lists them all.

**Then ordered** by how well each model suits the goal you chose, and by a score that weighs quality against
speed the way that goal does. Moving the goal from Fastest towards Smartest changes the working context, the
floors and the weights, and so changes the order.

**What it is for.** A plan is also made for a *workload* — what the model will be used for: `chat`, `coding` or
`agent` in the knowledge base today (`fire plan --workload coding`; without it, `chat`). A workload can set a
floor every goal keeps: `coding` and `agent` need a working window of 64 Ki tokens shared by two conversations at
once, and a model that calls tools. A model below that floor is set aside with the reason, like any other. The
plan's first lines say which workload it was made for, and the task its quality was judged on.

**Smartest ranks by quality for that task.** Under Smartest each model is scored on the benchmark the knowledge
base chose for the workload's task (today GPQA Diamond for `chat` and `agent`, LiveCodeBench for `coding`), taken
at what its source is worth — a score another publisher measured counts a little less than the publisher's own —
and at what its file keeps of it where that is known. With the knowledge base's policy as it is today, any speed
of 15 tokens a second or more counts as fast enough, so the most capable model that is fast enough comes first,
and of two builds of it the more precise. A model with no score for the task comes after every model with one,
and says so (`QUALITY_UNKNOWN_RANKED_LAST`). A plan that keeps part of a model in main memory beside the graphics
card comes before one that runs whole on the card only when it scores at least three points higher; under
Fastest it never does (`OFFLOAD_DEFERRED`).

A plan for `coding` or `agent` asks the engine to serve two conversations at once from one shared cache: the
memory the plan counts is that one cache, and each conversation may reach all of it. An engine recipe that
cannot start the engine that way refuses the plan with the value it cannot take, and the plan is incomplete
(exit code 10) rather than quietly made for one conversation.

Two honest gaps, which the ranking states whenever they apply:

- **Under the other goals, quality is not compared yet.** Fire does not rank a model lower because nobody has
  scored it. Until every candidate has a score and the knowledge base turns quality on for a goal, quality takes
  no part in the comparison, and Fire says so. While that is so,
  which goals each model's entry suggests it for comes first in the order and the score second. As soon as every
  candidate in a ranking has a score, the score comes first: nothing has to be switched on for that.
- **How much a smaller quantisation costs in quality** has a weight in the policy and no measured figure behind
  it yet, so it takes no part either.

## Disk

For the file it would download, Fire compares the exact size with the free space on the volume that holds its
model store, and tells you when the download is large enough to ask you first. It reserves nothing and writes
nothing while planning.

## What a plan changes

Nothing. Reading the catalog, planning memory, estimating speed and ranking are calculations over the knowledge
base and the probe's report. No file is downloaded, nothing is installed and no setting is touched until you
approve a plan.
