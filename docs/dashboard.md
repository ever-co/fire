---
title: "The dashboard"
description: "The second area of the page Fire serves: what Fire on this machine serves, keeps and has measured, kept current as it changes, and the acts Fire offers on each."
sidebar_position: 12
---

The dashboard is the second area of the page Fire serves on this machine, beside [the setup view](/setup-view).
Setup ends with an endpoint that answers; from then on the dashboard answers the questions that come after: is it
still answering, which model is loaded, how much memory does it hold, who has a key, and is there anything Fire
needs you for.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. The dashboard's frame and its nine pages are built and draw live data from Fire; each
page says, in one sentence, what this Fire does not serve yet. Still to come: each benchmark record's conditions,
two to four records side by side, and running a benchmark from the page. The pages were walked in a browser on
Windows, at a wide and a phone-sized window, with the stand-in engine; a real graphics card's readings, the desktop
app's window, and a keyboard and screen-reader pass by a person are still to do.

:::

## Which area opens

The page opens on **Setup** while there is a setup to do or to finish: a new machine, a setup under way or
tuning, a setup that failed with nothing served, a plan waiting for your approval or an answer, a restart to
make, or a machine whose hardware changed since its models were planned. Otherwise it opens on the dashboard's
**Overview**. The two areas are always one press away at the top of the page, and once you choose one it stays
open until you choose the other.

## The pages

The pages are listed on the left (above, on a narrow screen). Choosing one takes you to its heading. A page has
no address of its own: the page Fire serves is opened from Fire, once, and a reload asks you to open it again
(`fire open`).

| Page | What it shows | What you can do there |
|---|---|---|
| **Overview** | Fire's state, version and channel; where its knowledge base stands; the endpoint's address with each model it serves, whether it is serving now, and its measured speed beside the estimate with what each rests on; the alerts Fire raises | copy the address; open Setup to plan again; go where an alert is dealt with |
| **Models** | each device's budget and what is held there, and each model with whether it stays loaded, its state, the memory it claims, the requests in flight and when it was last used; the models kept; the catalogue of the knowledge base in use | load and unload a model, where Fire offers it |
| **Services** | each engine Fire supervises: its state, process and port, since when, its restarts, how it last ended, how it is confined, and the memory it claims | start, stop and restart, where Fire offers it; read the last lines of its log |
| **GPU and system** | what the machine is, as the probe found it; how busy it and its graphics processors were, their memory, temperature and power, and the free space where models are kept — over the last fifteen minutes (growing as Fire sends each reading), the last day or the last thirty days, each chart with its readings as a table | choose the range |
| **Usage** | a chart of requests per day, one bar per model, with its table; per day and model, the requests, errors, tokens in and out (or *not counted* where no engine stated them), and the first byte and generation speed at the quantiles Fire states. Fire keeps counts and times only, never what was asked or answered | — |
| **Benchmarks** | every benchmark record, oldest first, as Setup draws a run's, and how many the file holds. Each record's conditions and two to four side by side are still to come | nothing yet: running a benchmark of a served model is planned, and the page says no Fire offers it |
| **Runs** | every run, oldest first, and one run with its record, its review or plan, its journal and what it measured — drawn exactly as Setup draws them | undo a run Fire says may be undone; carry a setup run on |
| **Connect** | the base address, the models, ready-made commands and the keys by name; whether programs on this computer may call the endpoint without a key; the web pages allowed to call it from a browser (they still need a key) | make a key (its text is shown once); revoke one, where Fire offers it; let programs on this computer call without a key (asked first), or turn that off |
| **Settings** | Fire's version and channel and its updates: the release running, the last check and why it failed, the release available and what applies to it; the knowledge base; the brain; what the configuration is for; the models folder; sharing: whether it is on and who chose, what is shared in Fire's own sentence, the next payload exactly as it would leave the machine, and what was sent | check for a release, and install one where Fire offers it; change the update mode; sync the knowledge base; choose a brain; open Setup to plan for something else; turn sharing off, or on (asked first), and send what is waiting where Fire offers it |

## What the dashboard never does

It decides nothing. It draws Fire's documents in Fire's order and Fire's words: it sorts nothing, works out no
figure from other figures, and colours nothing by a number of its own — what is wrong is what Fire says is wrong.
A button exists only where Fire offers the act, and an act that takes something away (stopping an engine,
unloading a model, revoking a key) asks you first, with **Cancel** as its first button. When Fire refuses an act,
the page shows Fire's own sentence and code beside it.

The dashboard removes no model file: a model file is removed by undoing the run that fetched it, on **Runs**, with
"also remove the model files". Whether Fire starts when you sign in is not shown here yet; `fire service install`
and `fire service uninstall` set it (see [Releases, updates and the service](/updates#the-service)).

It keeps nothing: no storage, no cookie, and a log's lines only while you read them. It never shows a key's text
after the moment it was made, and nothing asked of or answered by a model, which Fire does not keep.

## Live

The dashboard follows Fire's events: a page changes when Fire says something changed, and nothing is asked on a
timer. When Fire stops answering, the header says so, and every page is read again when it answers. **Read this
page again** reads the open page's documents at any time.

## Sharing benchmark results

Fire shares anonymous benchmark result rows with its knowledge base **by default**, and sends nothing until a
person has seen the switch. Setup's first step shows it, with Fire's own sentence of what is shared and a box ticked
as Fire says; pressing **Start** records your choice. The dashboard's Settings page shows the switch first, then
whether sharing is on, who chose and when, where rows go, how many wait, the next payload as the exact text that
would be sent, and every exchange with the ingest. Turning sharing off is immediate, and what was waiting is never
sent (it stays on this machine); turning it on asks you first and shares what is measured from then on. The same switch is `fire share on` and `fire share off` in a terminal.

**Nothing can be sent yet.** No build names an open ingest, so the page says so and a send ends with
`INGEST_NOT_OPEN`; the rows stay on this machine. See [Privacy](/privacy).
