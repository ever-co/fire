---
title: "The setup view"
description: "A page in your browser that sets up Ever Fire on this machine, step by step: what it found, the plan it proposes, your approval, and the setup as it happens — served from your own machine, with nothing fetched from anywhere else."
sidebar_position: 11
---

The setup view is a page in your browser that sets up Fire on this machine. It shows what Fire found, proposes
a plan, waits for your approval, and shows the setup as it happens — the same information the
[command line](/cli) prints, laid out to be read by someone who has never run a model on their own machine.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. The page takes you through the whole setup: the plan, your approval, the step
that needs an administrator, the restart, the setup as it happens, what was measured, a key and undo. Fire
changes nothing until you approve a plan. `fire serve` serves the page itself, from the program; how to open it
is under [Looking at it today](#looking-at-it-today).

A whole setup has been completed on the page on Windows only, with stand-ins for the administrator's prompt, the
restart and the engine. Not yet tried: the page on Linux or macOS, or in a second browser engine; a real
administrator's prompt and a real restart; a person new to Fire at the page; and a person's passes with the
keyboard alone and with a screen reader.

:::

## The steps

The page is ten steps, listed on the left (above, on a narrow screen, where a link at the top of the list goes
straight to the step shown). Fire's own documents say which step the setup is at; that step is marked, the ones
before it are done, and you can open any step to read it. When a button you press moves the setup on — **Plan**,
**Approve and set up**, **Carry on** — the page takes you to the step that opens.

| Step | What you see, and what you can do |
|---|---|
| **1 Welcome** | what Fire will do, what leaves the machine and to whom, whether benchmark results are shared, and that every change can be undone. Where this Fire offers sharing, the switch, with Fire's own sentence of what is shared and the next payload exactly as it would be sent; a Fire that does not offer it says that it shares nothing. **Start** records that choice, where there is one, then fetches the knowledge base and measures the machine. No build sends anything yet: there is nowhere open to send it to (see [Privacy](/privacy)) |
| **2 Knowledge base** | the release in use, when it expires, and how it was trusted; **Fetch the knowledge base** |
| **3 Brain** | every brain the knowledge base offers, what each needs of a machine, and whether this machine meets it. **Use this brain** on each brain the page can choose — one on this machine, or Ever's, which also needs **Sign in** (the page shows the code and the address) — and **Plan with no brain**, which is what Fire does until you choose; a key of your own is set in a terminal with the command the brain shows, `fire brain set byok` |
| **4 This machine** | operating system, processor, memory, graphics processors, storage and power, as the [probe](/machine-probe) read them, and the hardware class. **Measure this machine**; where it has more than one device, the device a plan is for |
| **5 What it is for** | what matters most, what you will use it for, and a model of your own choosing, with Fire's ranking beside them once the machine is measured (until then, **Measure this machine**). **Plan** makes the plan and changes nothing |
| **6 Review** | a question the setup asks you, when it asks one, with each answer a button; the plan, every step that needs an administrator and why, the downloads and the totals; then the approval: the permission the plan was made for, each consent it needs, the restart, and **Approve**, which asks once more with the counts — until every consent is ticked it cannot be pressed, and the page names the ones still to tick beside it. Under a slot's choice the other candidates that fit can be opened and one chosen instead; a plan made again with a wider permission is for the model you chose |
| **7 Setting up** | each state of the run and each action as it goes, a download's bytes, where the system asks for an administrator, a restart, **Carry on** and **Cancel the setup** |
| **8 What was measured** | the benchmark beside the plan's estimate — where a test has no figure, Fire's reason for it, in its own words; where the machine was not as the benchmark requires, that those figures count for nothing and held nothing up — the tuning and its chart, what is running now, and the machine's calibration |
| **9 Ready** | the endpoint's address, each model it serves, commands to try it with one button to copy each — the page says "Copied", or, when the browser does not let it copy, that the command is selected for you to copy — and **Make a key**; and **Undo** |
| **10 Plan again** | when the hardware or a driver has changed since the setup, **Plan again for this machine** |

Which buttons a step shows is Fire's answer, not the page's: a command Fire would not take now is not drawn. A
command that was sent says so; what came of it shows when Fire reports it. Whenever the setup stops — it waits for
you or for a restart, it is done, it failed or it was cancelled — the page reads everything again by itself, so
In the tuning chart, match the number beneath a bar to its numbered row in the table.
The table gives the full settings, speed and spread for that trial. The dashed line marks
the original plan. A **kept** label identifies the configuration Fire retained.

**Ready** and **What was measured** show what is set up at that moment; **Read everything again** is only needed for
a change made somewhere else, such as a command in a terminal.

**Plan** on step 5 plans one kind of model: the `text` slot. A setup of several kinds — embeddings, speech,
images beside text — is planned in a terminal with [`fire setup --slots`](/cli#fire-setup). While `fire serve`
holds the state root, that command hands the run to the server, and the page follows it like any other: its
review shows every slot of the run.

### Reading a plan

A plan says, for each slot it sets up, what Fire chose and why:

- **The file**: the model, its quantisation and bits per weight, and its size.
- **The context** that would be served, beside the context the model was made for.
- **The memory**: how much is planned on each device of how much may be used there, what is kept free and what
  is to spare, split into weights, context cache, state and the engine's buffers; and how full the device is, as
  a share and a word — *room to spare*, *snug* or *tight* — where the knowledge base names one. A word the page
  does not know is shown as the share alone.
- **The speed**, and before the number, **what the number rests on**. The page always says the evidence level
  first — `prior`, `calibrated` or `measured`, each with what it means — and then what the prior behind the
  figure is: figures derived from published measurements, or a *proposal* with no measurement behind it, with
  the number of measured rows. A prior worked out from measurements people shared in the open says *derived
  from open community measurements*, with its number of rows, and never where they are published. Where a fixed
  cost per token was laid on the figure, the page says how many milliseconds and from which entry. Only then
  comes the figure, with its unit. Where the two ends of the estimate are
  the same figure, the page shows one figure and says that it tells you nothing about how sure it is. A speed is
  never a bare number.
- **Notes** beside the candidate they are about. A note is part of the answer, not an error: that the context
  is below the model's own length, that no measurement stands behind a figure, that quality was not judged
  because no task was named.

Below the choice come **the other candidates that fit**, in rank order, and **the candidates that were kept
out**, each with every reason and its figures ("needs 13.11 GiB … main memory allows 8.38 GiB … short by
4.73 GiB"). Each opens to the same detail as the choice.

Then **the downloads** — size, licence, where from, and whether it is large enough that Fire would ask for your
consent first — **the steps**, each with its safety class and how it is undone, the actions they resolve to,
and **the totals**. A figure nobody estimated says "not estimated"; it is never drawn as nought. When a recipe
declares its own way back, its steps stand apart under **How this is undone**: `fire undo` carries them out, the
setup never does. When a recipe declares that a failed step goes on with another of its variants, **If a step
fails** shows that variant with every action it would carry out and the digest of its list.

**Estimated download** counts the files in the plan before Fire checks the cache.
Fire skips files it can verify locally, including preloads on a Fire USB drive.
An offline setup can therefore show a positive estimate and transfer zero bytes.

Fire checks the estimates again after approval. If an estimate falls outside the approved range,
setup stops. **Review** shows what changed above the previous plan. **Plan again** uses the
saved machine profile. To update the available memory or performance figures, open **Step 4**,
choose **Measure this machine** and wait for it to finish. Return to **Review**, choose
**Plan again** and check the new estimates before approving. The previous approval stays
with the old plan.

When a controller's policy would have approved the plan by itself but did not, the review says so beside the
approval, with the policy's own sentence. A step that the policy left to you because nobody has verified its
variant (see [Managed by a controller](/managed-mode)) says so on the step itself: the variant, its recipe, and its
provenance, such as *derived*, with what that word means. Approving it is then your choice.

### When nothing meets what you asked for

An intent can ask for more than a machine can give. That is an answer, and the page draws it as one: what was
asked, how many candidates were judged, how many were kept out for each reason with an example, and the
nearest intent that does rank something here — with one button that shows how this machine ranks for it. Fire
does not plan for another intent in your place, and neither does the page.

### What this machine can run

Pick what matters most — `fastest`, `faster`, `balanced`, `smarter`, `smartest` — and, if you like, one model.
The page asks Fire and shows its answer: the candidates that rank, best first, and those kept out with their
reasons, drawn exactly as they are in a plan. Asking changes nothing and makes no run.

Fire ranks for the machine profile saved in its state root. A quick look at a machine measures nothing, so until a
profile is saved the page does not ask for a ranking: it says that the machine has to be measured first, with
**Measure this machine**. **Plan** works either way, because a plan measures the machine first.

### What a run is doing

Each stage the setup run enters, each action as it starts and ends, and a download's progress appear as they
happen, beside the steps, and so do what the setup waits for and the long operations — fetching the knowledge
base, measuring the machine. When an action needs an administrator, the page says so, and where the prompt is — a
dialog of the system, or the terminal Fire was started from — for as long as the system is asking. It never asks
for a password. The page tells what happens from the moment it connected; what a run did before that is in its
journal.

### What it says when something is missing

| What happened | What the page says |
|---|---|
| Nothing has been synced yet | that no knowledge base is in use, with the sentence Fire itself gives |
| There is no run yet | that there is none, and that **Plan** on step 5 makes one and changes nothing else |
| No profile is saved | that the machine has to be measured before Fire ranks for it, with **Measure this machine** |
| Nothing has been calibrated yet | that, in one sentence: it is not a fault |
| Nothing meets the intent | the reasons with their counts, and the nearest intent that ranks something |
| A model the release does not hold was asked for | Fire's own refusal, with its code and its reason |
| Fire is not running | that Fire is not answering, in every part, and that `fire serve` starts it. The page keeps trying, and reads everything again by itself when Fire is back |
| Fire refuses a request | Fire's own sentence, with its code and its reason — never a paraphrase |

## What it does not do

- **It changes nothing you have not approved.** Fetching the knowledge base, measuring the machine, choosing a
  brain and making a plan change nothing on the machine; only an approved plan does, and every change it makes
  can be undone except what the plan marks as one that cannot be.
- **It decides nothing.** Whether a model fits, which comes first, how fast it would be: Fire works those out,
  and the page shows what Fire said. The five intents, the meaning of every word such as `prior` or `S3`, and
  the name of every fact of the machine come from Fire's own description of its API, not from a list kept in
  the page.
- **It fetches nothing from outside your machine.** No fonts, no analytics, no images from elsewhere. An
  address that a document mentions — where a licence's text is, say — is shown as text, not as a link.
- **It holds no token.** See the next section.

## How the page reaches Fire

Fire's [local API](/local-api#what-protects-it) refuses any page that is not its own, and takes a token on
every request. `fire serve` serves this page itself, from files built into the program, at its own address —
`http://127.0.0.1:3473/` unless you changed the port. The same page holds the [dashboard](/dashboard): it opens on
Setup while there is a setup to do or to finish, and on the dashboard otherwise.

Fire opens the page for you — `fire serve --open`, or `fire open` when Fire is already running — at an address
that carries a one-time launch token after `#`. The page reads that token before it draws anything, removes it
from the address bar and the history at once, and exchanges it for a **session** it keeps in memory only — never
in storage, a cookie or an address. A page you reload, or open from a bookmark, has no session: it says so, asks
Fire for nothing more, and tells you how to open it again — `fire open`, or `fire serve --open` when Fire is not
running. The address works once and for one minute.

A session can read what the page shows and send every command the page draws. It cannot ask for a launch token,
and it cannot end the server: those take the admin token, which the page never holds.

For work on the page itself there is also a small development server. It serves the page from the source tree
and passes the page's requests on to Fire, and it is not part of the build:

- it sends them with Fire's own address in `Host` and **no** `Origin`, so the browser only ever talks to the
  server the page came from;
- it makes Fire's own checks first — a request addressed to another host name, or sent by another page, is
  refused before anything reaches Fire;
- it asks Fire for a one-time launch token, exchanges it for a session, and adds that **session** to every
  request it passes on. The browser never holds a token of any kind.

It passes on the page's commands too — a `POST` to one of Fire's writing routes only, from its own page, with a
body of at most 16 KiB — and never the two routes that hand out a token.

One thing follows that is worth knowing: **while that development server runs, another program on your machine
can use Fire through it without a token** — read, and send Fire's commands by naming the development server's own
page as their origin. Other web pages cannot: a browser names a page's real origin, and it is refused. This holds
only while you are running the development server; the page Fire serves has its own session and nothing in
between.

## Looking at it today

You need a built `fire`, and nothing else:

```text
fire serve --open
```

That starts Fire and opens the page in your browser with a session of its own. On a machine with no state root
yet it creates one first, as `fire state init` does. When Fire is already running, `fire open` opens the page
again with a new session. Step 1 then takes you from the start: the knowledge base, the machine, the plan.

To work on the page itself, you need the source tree, a built `fire`, Node 24 or later and pnpm, and the
development server described [above](#how-the-page-reaches-fire):

```bash
# 1. A state root, a knowledge base, a saved profile, and a plan to look at
fire state init
fire kb sync
fire probe --full --save
fire plan --intent balanced --profile "$(fire state --json | jq -r .root)/machine/profile.json"

# 2. Fire's local API
fire serve

# 3. The page, in another terminal, from the root of the source tree
pnpm install --filter ever-fire-web...
FIRE_STATE_DIR="$(fire state --json | jq -r .root)" pnpm --filter ever-fire-web dev
```

Then open `http://127.0.0.1:5173/`, and press **Plan** on step 5 to watch a run.

| Variable | Meaning |
|---|---|
| `FIRE_STATE_DIR` | the state root whose Fire the page shows. Needed: the development server reads the admin token from it to open its session |
| `FIRE_WEB_API_PORT` | the port `fire serve` listens on. Default 3473 |
| `FIRE_WEB_PORT` | the port of the development server. Default 5173 |

`pnpm --filter ever-fire-web build` followed by `pnpm --filter ever-fire-web preview` serves the built page the
same way, one port higher.

Both servers listen on `127.0.0.1` only.

## What comes next

| Not yet | Arrives when |
|---|---|
| Which profile a ranking was judged for, beside the ranking | the ranking says so; today only the class does |
| How a candidate's score is made up | it needs words of its own; the review carries the figures |
| What a run did before the page connected, replayed | the stream replays; today the run's journal holds it |
| Moving a slot, in the review, between kept loaded and loaded on demand | the review offers that edit; today the knowledge base's policy decides, and the plan shows which is which |
| Several kinds of model planned from step 5 | the page asks for slots; today a terminal does (`fire setup --slots`) |
| Other languages | a translation: the page's words are already kept apart from its code, and British English is the only language so far |
