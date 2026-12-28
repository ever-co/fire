# F14 — Dashboard

**Status:** M7. The dashboard is the second area of the one
SolidJS application in `apps/web`: nine pages that show, live, what Fire on this machine is serving, what it
holds, what it has measured and what it is set to do, and that let a person act on it through the local API —
overview, models, services, GPU and system, usage, benchmarks, runs, connect and settings. It builds on F12 §9,
F13 §9 and F11 §11, beside F17's, F18's and F19's M7 parts. It is built, except the parts of Benchmarks that
D-F14-35 names. What the dashboard needs that no spec serves yet is asked, by number, in §6.

**Owns:** `apps/web/src/dashboard` and its messages in the view's catalogue.
**Depends on:** F12 (every document and every writing route), F18 (the samples, the usage and the sharing
documents). It reads what F05, F06, F09, F10, F11 and F17 put behind F12's routes, and never a file.

## 1. Why

Setup ends with an endpoint that answers. From then on the questions a person has are different ones: is it
still answering, which model is loaded, how much of the graphics card does it hold, how fast was it measured
and how fast is it now, who has a key, how many requests did it serve this week, is there a newer Fire, and how
do I stop it. The command line answers each of those, one command at a time (`fire status`, `fire keys list`,
…). The dashboard answers them on one screen and keeps the answer current, in the browser or in the desktop
window (F16), with the same words.

It is also where the view's rule is most tempted. A dashboard is the place where "colour the temperature red
above 85 °C", "sort the models by speed" and "show the speed-up since last week" creep in, and each of those is
a decision with a number in it that nobody tests against the knowledge base. So this spec takes F13's rule
over unchanged and states it again for pages that write: **the dashboard holds no decision and no engine, model
or hardware knowledge. It draws the documents the local server gives it, in the order and the words it gives
them, and a button exists only where the server offers the act.**

## 2. Scope

**In (M7).** The nine pages of the architecture (§14.2), each from the server's documents:

| Page | Shows | Acts (each only where offered) |
|---|---|---|
| Overview | Fire's state, the endpoint and each model it serves with its served context, its measured speed and its basis, the alerts the server raises | opens the setup area to plan again; reads again |
| Models | the models served now and how (resident, on demand, loaded, cold); the models in the store with their size, origin, licence and who uses them; the catalogue judged for this machine | load, unload, remove; plan with another model (in the setup area) |
| Services | each supervised engine: state, process, port, restarts, last exit, confinement, memory claimed, the tail of its log on request | start, stop, restart |
| GPU and system | per graphics processor: busy, memory used of total, temperature, power; the processor, memory and the free space where models are kept — live, and over the last day and the last thirty days | — |
| Usage | per model and day: requests, errors, tokens in and out where the engine counted them, time to first token, generation speed — counts only | — |
| Benchmarks | every benchmark record, newest last, with its figures and their basis; two to four side by side | run a benchmark of a served model |
| Runs | every run, and one run with its record, review or plan, journal and measurements, drawn by F13's own components | undo and carry on, where offered |
| Connect | the base address, the models, the keys by name, ready-made commands, access without a key, the origins allowed to call the endpoint from a browser | make a key (shown once), revoke one; change the two settings |
| Settings | Fire's version, channel and updates; start at sign-in; the knowledge base; the brain; what the configuration is for; where models are kept and the download rate; sharing with its exact payload and receipts; the attachment (M8) | check for and install an update; change each setting; sync; choose a brain |

**Not in M7, on purpose.** Each is a decision, not an omission:

| Not built | Why not now | Comes with |
|---|---|---|
| Starting a run from a dashboard page | one place starts runs: the setup area (F13 §9), which shows the review and the approval. A dashboard button that planned would be a second, smaller setup | — (the pages open the setup area) |
| Editing a configuration by hand (an engine's flags, a context size) | the configuration is a plan's, made and measured by a run; a hand edit is a configuration nobody measured | never in v1 |
| An engine or driver update applied from the dashboard | an engine update is a run with a plan, a benchmark and an undo (architecture §17); the alert opens the setup area | the run kind that updates (F09) |
| Thresholds, colours by value, "hot", "slow", "low" | a threshold is knowledge (AGENTS.md rule 2); the server raises an alert when the knowledge base says so | the alert of `AR-F12-F14-2` |
| The pages of an attached machine's policy | F19 | M8 |
| Moving the model store to another folder | a move of many gibibytes with its own failures and undo; a changed folder applies to new downloads (`AR-F05-F14-2`) | when F05 specifies a move |
| A provider's API key typed into a page | F12 Q-F12-15 stands | not decided |
| Reading another machine | pairing (architecture §19) | after v1 |

**Out, always.** What a status, a service, a model, a benchmark, a sample, a usage row, a setting or an alert *is*
belongs to the spec that defines it. The dashboard defines none of them and never reads a file of the state root.

## 3. The rules it is built inside

F12 is the security boundary and F13 is the application; the dashboard is built inside both, and asks for a
change of neither's checks.

| The rule (where) | What the dashboard does |
|---|---|
| The page is served by Fire at its own origin and holds its own session, in memory, in one module (F12 D-F12-53, D-F12-54; F13 D-F13-31, D-F13-32) | uses that session through the shared client; it has no module of its own that sets `Authorization` or reads the address |
| A write is a typed command to the `Host`, and can cause what the command line can cause and no more (F12 D-F12-57, D-F12-58) | every act of §2 is a route of the generated table whose command a person could type (`AR-F15-F14-1`) |
| What may be pressed is the server's answer (F12 D-F12-65; F13 D-F13-33) | draws a button only where the document names the act in its `offers`, and never a disabled one with a reason it made up |
| Documents only gain fields; a feature is asked for by name (D-F12-24) | each part of a page is drawn where `status.api_features` names its feature, and otherwise says in one sentence that this Fire does not serve it |
| A stored document is served as it was written (D-F12-26) | figures are formatted, never parsed and printed again (D-F13-16) |
| No remote resource; a content-security policy that allows the server's origin and nothing else (D-F13-13, D-F12-53) | the same page, the same policy |
| One language today, ready for others (F13 D-F13-50) | its sentences are messages of the same catalogue |
| Accessible at WCAG 2.2 level AA (F13 D-F13-49) | the same tests, and a table beside every chart |

## 4. Decisions

### The application

**D-F14-1 — One application, two areas, and the server's words say which opens.** The frame of the application
(F13's, `AR-F13-F14-1`) has two areas: **Setup** (F13) and the **dashboard** (this spec), both always reachable
from its header. When the page has its session, it opens Setup when `status.state` is `new`, `setting_up`,
`tuning` (a setup run in its `TUNE` state, F12 D-F12-65) or `error` (setup failed and nothing serves), when
`status.setup.waiting` is present, or when `status.setup.rerun` is present; and the dashboard's Overview
otherwise. The rule is presentation — which area to open for which of the server's words, like F13's step table
(D-F13-34) — and a test walks it over every recorded status. A person's own choice of area holds until they
make another.

**D-F14-2 — Pages are chosen without an address.** Which page of the dashboard is open is a signal of the
application, not a path or a fragment. The dashboard's navigation is a list of buttons inside a `nav`
landmark, the open one marked `aria-current="page"`; choosing one moves focus to the page's heading. The
page writes nothing to `location` or `history`. *Reasons:* the server serves `/` and nothing else without a
token (D-F12-53), so a path of the application's own would be a `401` on reload; the fragment carries the
launch token and the session module removes any fragment before anything runs (D-F13-32), so a fragment of
the application's own would be the second thing it has to tell apart from a token; and a reload ends the
session anyway (Q-F12-14), so an address that remembered the page would open a page with nothing to show.
*Given up:* a bookmark of a page and the browser's back button between pages (Q-F14-1).

**D-F14-3 — No run-time dependency is added.** `solid-js` stays the only package that reaches the browser
(D-F13-2). Charts are SVG drawn by the dashboard's own components, as the tuning chart is (D-F13-28); there is
no router (D-F14-2), no chart library, no state library and no data-fetching library. A test fails if
`dependencies` gains an entry. Considered and left out, with the reason:

| Left out | Why |
|---|---|
| A charting library | every chart here is a line or a bar over at most a few hundred points the server has already reduced (D-F14-20); the libraries that draw them bring tens of thousands of lines, draw on canvas (which a screen reader cannot read), or animate |
| A router | D-F14-2 |
| A table component kit | a table here is a `table` with a caption and header cells; sorting it would be the page deciding an order (D-F14-6) |

**D-F14-4 — Where the code lives, and what it shares.** `src/dashboard/` holds `Dashboard.tsx` (the area: its
navigation and the open page), `pages/` (one module per page of §2), `parts/` (what more than one page draws:
a series chart and its table, an alert, an `offers` button row, a confirmation), and its own tests. It imports
F13's components for everything F13 already draws — a run's record, review, plan outline, journal and
measurements, a candidate, the brain card, the endpoint card, the judged catalogue — and never draws one of
those itself: a run looks the same in both areas because it is drawn by one component (the rule of D-F13-22). A
test fails when a module under `src/dashboard` defines a component that renders a review, a plan or a candidate.
What both areas need and neither owns — the frame, the session, the client, the stream, the formatting, the
catalogue — is `src/shared`, F13's; a change there that this spec needs is asked of F13 (§6).

**D-F14-5 — Every part says whether this Fire serves it.** Each part of a page names the feature it needs
(table of §6.1). Where `status.api_features` names it, the part reads its document. Where it does not, the part
is drawn with one sentence — "This Fire does not serve the usage of its models" — and no request is made; where
the status is not known yet, the part says nothing about what the server serves. A Fire of M5 opened with an
M7 page is therefore a page whose parts say what they cannot show, never a page of errors.

**D-F14-6 — The dashboard decides nothing.** It never:

- colours, marks or words a value by comparing it with a number of its own (a temperature, a speed, a share of
  memory, a count of restarts, an age). A value is drawn with its unit; what is wrong is what the server says
  is wrong, in `alerts` (`AR-F12-F14-2`) or in a state word;
- orders anything: a list or a table is drawn in the order of the document, and offers no sort;
- works out a figure from figures: no sum, average, ratio, difference, rate, percentage, "uptime" or "time
  since" — a duration is drawn only where the document states one, and a moment is drawn as a moment
  ("running since 10:42"). Where a page needs a total, the document carries it (`AR-F05-F14-1`);
- joins two documents to fill in a fact, except by an id one of them states for the other (a `service_id`, a
  `run_id`, a device's stable id), never by a name;
- names an engine, a model, a vendor, a client application or a hardware word in its source.

A test reads the sources under `src/dashboard` and fails on `.sort(`, `.toSorted(`, `.reverse(`,
`.toReversed(`, `.reduce(`; on `Math.` and on a number literal other than `0` and `1` outside `parts/`
(a threshold needs a number; the chart's geometry and the page's own limits — how many records may be compared,
how many points are drawn — are the only numbers this area needs, and they live in `parts/`); on a
knowledge-base identifier; and on a sentence outside the catalogue (A-F14-3).

**D-F14-7 — Live by events, and read again only when an event says so.** Nothing on a dashboard page polls.
The page holds the one event stream of the application (D-F13-9) and reads a document again when an event says
it changed:

| Event (§6) | Read again, or drawn from the event |
|---|---|
| `status` (`AR-F12-F14-3`) | `Status` is drawn from the event's own data: the state, the endpoint, the alerts, the setup, the operation |
| `services` (`AR-F12-F14-3`) | the services list is drawn from the event's own data |
| `setup` (F12 D-F12-64) | `status.setup` is drawn from the event's own data, so the area rule (D-F14-1) and Runs follow it where `status` events are not served |
| `sample` (`AR-F18-F14-3`) | appended to the live charts of GPU and system; nothing is read |
| `operation` (F12 D-F12-64) | the operation's state; when it ends, the documents it changed (a benchmark: the records; an update: the status) |
| a run's events (D-F12-28) | as F13 draws them, and the runs list when a run is new |

Everything else — the store, the usage, the benchmark records, the history of a series, the settings, the keys
— is read when its page opens and when the person asks ("Read again"), and once more when the stream opens again
after Fire had stopped answering (D-F13-19). Usage changes by the day, and history by the minute; a person who
watches it asks.

**D-F14-8 — An act is a typed request with a person's choice in it, and only where it is offered.** Every
button of §2 sends one route of the generated table through the client's `post` (F13 D-F13-51), with a body
made of the person's input and of values a document carries, copied as they are (F13 D-F13-33): a
`service_id`, a model's id, a key's name typed by the person, a setting's new value chosen from what the
settings document allows. The page computes nothing it sends. Each object a person can act on carries the
acts the server would accept for it now, `offers[]` (`AR-F12-F14-12`): a service `start`, `stop`, `restart`;
a model `load`, `unload`, `remove`; a key `revoke`; the update `check`, `apply` (F17's words); a setting is writable
where the settings document says so. An act that is not in `offers` is not drawn. After an act is accepted the
page shows that it was asked and waits for the server's events and documents to say what came of it (`202` is
"asked", not "done").

**D-F14-9 — An act that takes something away is confirmed in words, once.** Stopping or restarting a service,
unloading a model, removing a model from the store, revoking a key, turning sharing off or on, installing an
update and changing where models are kept each open a confirmation that says, in the catalogue's fixed words
and with the object's name from its document, what will happen and what will not: "Programs that use
`<model>` on this computer get no answer until it is started again. Nothing is removed." The confirmation's
first button is the one that does nothing (`Cancel`), `Escape` closes it, and focus returns to the button that
opened it (D-F13-49). Turning sharing off, which takes nothing away, is not confirmed.

### The pages

**D-F14-10 — Overview.** From `Status` (by its event) and `GET /fire/v1/capabilities` (`AR-F12-F14-1`):

- *Fire.* The state as a word with the server's sentence; the version and the channel; the knowledge base's
  release and its posture from `GET /fire/v1/kb` in the server's words.
- *The endpoint.* `endpoint.base_url` with a button that copies it, and per model the document states: slot,
  model, served context, residency and whether it is serving now or the reason word and sentence when not; the
  measured generation speed with its basis drawn before it (D-F13-22's order: evidence, then basis, then the
  figure with its unit and depth), from the benchmark record the capabilities document names; and the plan's
  estimate beside it with its evidence level — two figures side by side and nothing worked out from them
  (D-F13-42).
- *Alerts.* `status.alerts[]`, each as the server's sentence with its code and the moment it was raised, and,
  where the code is one of the table below, a button that opens the place where it is dealt with. The table is
  presentation, like D-F13-34's:

  | Alert code (source) | Opens |
  |---|---|
  | `PROFILE_CHANGED` (F12 D-F12-66's `setup.rerun` reason) | Setup, "Plan again" |
  | `MODEL_DEGRADED`, `MODEL_NOT_SERVED` (F10, F11) | Services, at that service |
  | `KB_EXPIRES_SOON`, `KB_EXPIRED` (F03) | Settings, the knowledge base |
  | `FIRE_UPDATE_AVAILABLE` (F17) | Settings, updates |
  | `ENGINE_UPDATE_AVAILABLE` (F09, `AR-F09-F14-1`) | Setup |
  | any other | nothing: the sentence and the code are the whole alert |

- *Nothing set up.* With no model set up, the page says so and opens nothing by itself; the frame's rule
  (D-F14-1) has already opened Setup for a new machine.

**D-F14-11 — Models.** Three parts, each from its own document and in its order:

1. *Served now* — `GET /fire/v1/residency` (F11 D-F11-58, M6; admin only there, so a session is asked for,
   `AR-F11-F14-3`): per device the budget and what is held, as the
   document states them; per instance its model, slot, residency, state, claim, requests in flight and the
   moment it was last used. Load and unload where offered, unload confirmed (D-F14-9). An on-demand model that
   is cold says that a request will load it, in the server's words.
2. *In the store* — `GET /fire/v1/models` (`AR-F12-F14-6`, F05's inventory): each model with its files, size,
   whether it was downloaded or adopted from another tool, its licence, the slots that serve it and the runs
   that keep it; the store's total and the free space of its volume as the document states them. "Remove"
   where offered — the server offers it for a model no slot serves — confirmed with the size it frees, as the
   document states it. A model adopted from another tool says that removing it here removes Fire's link and
   never the other tool's file (F05's adoption: "link or reference, never move or delete"; `AR-F05-F14-1`).
3. *The catalogue for this machine* — F13's judged catalogue component (D-F13-24), read-only here; on a
   candidate, "Plan with this model" opens Setup at "What for" with that model as the person's pick, and the
   person carries on there (D-F14-1, Q-F14-3).

**D-F14-12 — Services.** From the `services` event and `GET /fire/v1/services` (D-F12-47): each instance with
its id, model and slot, its state word and sentence, its process id and port (D-F11-22: the person who runs the
machine may see it), "running since" the moment the document states, its restarts, its last exit with its code
and sentence, its confinement as F10 states it (D-F10-70), and the memory it claims from the residency
document by its `service_id`. Start, stop and restart where offered (`AR-F12-F14-4`), stop and restart
confirmed. "Show the last lines of its log" reads `GET /fire/v1/services/{service_id}/logs` (`AR-F12-F14-5`)
only when pressed, draws the lines as text in a `pre` with no markup, and forgets them when closed: a log can
hold what an engine printed about a request, and the page keeps none of it longer than it is shown.

**D-F14-13 — GPU and system.** From `GET /fire/v1/machine` for what the devices are, and F18's series
(`AR-F18-F14-1`) for how they are used:

- per graphics processor, by its stable id and the name the series carries: busy, memory used and total,
  temperature, power; per machine: the processor busy, memory used and total, and the free space of the volume
  the models are kept on — each a chart with its table (D-F14-20);
- three ranges, each one of the server's: *live* (the last fifteen minutes, then grown by `sample` events),
  *the last day* and *the last thirty days*, at the step the server chooses for each (`AR-F18-F14-1`);
- a reading the system does not give is `null` in the document and drawn as "not reported" (D-F13-16): a gap
  in the line and those words in the table, never nought;
- a machine with no graphics processor says that the probe found none, in the server's words (`/machine`),
  and draws the rest.

**D-F14-14 — Usage.** From F18's daily document (`AR-F18-F14-2`): per day and model, requests, errors, tokens
in and out, the time to first token and the generation speed at the quantiles the document states, for the
days it keeps; a chart of requests per day per model, and the table. A count the engine did not report is
absent and drawn as "not counted" — Fire counts no token itself (F11 D-F11-24). The page says once, at its top,
that Fire keeps counts and times only, never what was asked or answered.

**D-F14-15 — Benchmarks.** From `GET /fire/v1/benchmarks` (`AR-F12-F14-7`): every record in the document's
order, each with the model and file, the engine's build and backend and the configuration as the record states
them, its figures with their units and depths, and the conditions it was measured in (D-F06-33/34: an unknown
condition is "not known", never "no"). The person may tick two to four records and see them side by side, row
by row, the same figure of each in one row: no difference, ratio or verdict is drawn. "Run a benchmark" lists
the models the endpoint serves now, the person picks one, the confirmation says that the model and the machine
will be busy for a while and the endpoint slower meanwhile, and `POST /fire/v1/benchmarks` starts an operation
of kind `bench`, followed on the stream; when it ends, the records are read again.

**D-F14-16 — Runs.** `GET /fire/v1/runs` drawn in the document's order (oldest first, D-F12-22) with each run's
kind, intent, state in the server's words and creation moment, and a link at the top to the newest; one run
opened by the person is drawn by F13's components (D-F14-4) from `/runs/{run_id}`, `/review` or `/plan`,
`/journal`, `/tuning` and `/bench`. Undo appears for exactly the runs `GET /fire/v1/undo` marks `may_undo`
(F12 D-F12-63; F13 D-F13-44, whose confirmation is reused); carrying a setup run on appears where
`status.setup.offers` holds `resume` for that run. Nothing else is offered for a run here.

**D-F14-17 — Connect.** For a person wiring a program to the endpoint:

- the base address, each served model's name with a button that copies it, and the ready-made commands of
  `status.endpoint.examples` (F12 D-F12-67), with `<key>` replaced only by a key made on this page and still
  in its memory — the endpoint card's own rule (D-F13-43), drawn by its component;
- the keys of `GET /fire/v1/keys` by name and date; "Make a key" (a name, an `Idempotency-Key` made when
  pressed) shows the key's text once with a copy button and the sentence that it will not be shown again;
  "Revoke" where offered, confirmed;
- *Programs on this computer without a key* — the setting of `AR-F11-F14-1`, drawn with the sentence of what it
  allows and what it never allows (a web page), changed through the settings route and confirmed;
- *Web pages allowed to call the endpoint* — the list of `AR-F11-F14-2`: each origin as text with "Remove", and
  a field to add one, sent as typed; what the server refuses is drawn as its refusal. The page explains that a
  page so allowed still needs a key, and does not check an origin's shape itself beyond the contract's pattern.

The page names no client application: a program that speaks the common chat-completions API shape needs the
address, a key and a model's name, and those are what it shows (Q-F14-4).

**D-F14-18 — Settings.** One page of parts, each from its document and each changed only through it:

| Part | Reads | Changes |
|---|---|---|
| Fire | `status` (version, channel), `GET /fire/v1/update` (F17, `AR-F12-F14-9`): the version available, its notes as text, when it last looked | "Check now" and "Install" where offered (`check` and `apply`, each an operation followed on the stream; the desktop window learns of the restart from F16); F17's update mode, among the values its document offers |
| Start at sign-in | the settings document's `service.at_sign_in` (F17) | the setting. The desktop app's own entry is the app's (F16 D-F16-15) and is not drawn here |
| Knowledge base | `GET /fire/v1/kb` | "Sync now" (`POST /fire/v1/kb/sync`, F12 D-F12-63) |
| Brain | F13's brain card | as F13 D-F13-37 |
| What it is for | the intent and workload of the run that published the configuration, from its `run.json`, as text | "Plan for something else" opens Setup at "What for" |
| Models folder and downloads | the settings document: `models_dir` and the free space of its volume, `download_rate` | each where the document marks it `writable`, confirmed, with the sentence that a new folder is used for new downloads and the models already kept stay where they are (`AR-F05-F14-2`). Until F05 builds a store outside the state root (its Q-F05-8: the setting is not read today), `models_dir` is not writable and is drawn as a value only |
| Sharing | F18's sharing documents (`AR-F12-F14-10`): whether it is on, the exact next payload, the receipts of what was sent | the switch |
| Attached to | the attachment (F19, M8) | nothing: read-only, and absent until M8 |

A setting the settings document marks `managed` (F19: a controller holds it) is drawn with its value and the
sentence that it is managed, and offers no change. The listening port is not a setting of this page: changing
it would cut the page off from the server it is talking to.

**D-F14-19 — Sharing shows the bytes.** The preview is the payload exactly as F18 would send it next, drawn as
text as it arrived (D-F13-16: the server's own text, never a value printed again), under the sentence that this
is everything that would leave the machine; the receipts list each send with its moment and the payload's
digest as the document states them; the switch says what it does in one sentence each way and is the first
control of the part. With sharing off the preview still shows what would be sent if it were on. *Reason:*
sharing is on by default, with an opt-out, on the condition that the person can see exactly what is sent and
stop it; a summary of the payload would be the page's reading of it.

### Charts

**D-F14-20 — A chart is a picture of a table the server sent, and the table is beside it.** Every chart is an
SVG drawn by `parts/chart` from one series document:

- one line per series (one bar per value for usage by day), on a time axis in the reader's time zone and a
  value axis in the series' unit with its first gridline at nought for counts and memory, and at the series'
  lowest value otherwise, stated in the axis' label; no smoothing, no interpolation across a gap, no animation;
- a `null` point is a gap; the line resumes at the next point;
- the server reduces history to the step it states (`AR-F18-F14-1`), so a chart holds at most a few hundred
  points; the page draws what it is sent and drops nothing, and a series longer than 2 000 points is drawn
  as its table only, with the sentence that it is too long to draw;
- several series of one unit share an axis; series of different units are never drawn on one chart;
- the series are told apart by their label and a dash pattern as well as a colour, and the legend is text
  (D-F13-14: nothing is said by colour alone); the colours are the stylesheet's and pass its contrast test;
- the table below holds the same points, one row per moment, one column per series, each value formatted with
  its unit and "not reported" for a gap; the chart is `aria-hidden` and the table is what a screen reader reads,
  with a caption that names the series and the range.

### Privacy and words

**D-F14-21 — What a dashboard page shows and keeps.** It draws what this machine's server sends to the person
who holds this machine's session, so it may show what never leaves the machine: a port, a process id, a key's
name, the models folder. It never shows: a key's text except once at its making (D-F13-43); a request's or an
answer's content (there is none in any document it reads, F11 D-F11-24, F18); a path other than the models
folder in Settings (D-F13-27's rule for every other path). It keeps nothing beyond the page's memory: no
storage, no cookie, no cache entry (D-F13-12), and a log tail only while it is open (D-F14-12).

**D-F14-22 — Words, accessibility and languages are F13's, extended.** Every sentence of the dashboard is a
message of `src/i18n/en-GB.ts` under `dashboard` (F13 D-F13-50), in plain British English, in the product's own
words; a moment, a number and a size go through `Intl` and `format.ts` (D-F13-16). WCAG 2.2 level AA as F13
D-F13-49 states it, with, for the dashboard: the navigation is a list of buttons with `aria-current`; a chart's
table is its accessible form (D-F14-20); a live chart announces nothing (it changes at every sample) and its
table is read when asked; an alert that arrives is announced once in the polite region, and an alert that says
a model stopped answering in the assertive one; every page reads at 320 CSS pixels without scrolling sideways
— a wide table scrolls inside its own region with a visible focus, never the page — and fits 1470 × 695.

### Evidence

**D-F14-23 — Fixtures are recordings, and a GPU's readings are recorded readings.** The dashboard's fixtures
follow F13's rule (D-F13-20, D-F13-52): every document a test reads was served by a real `fire serve` and
recorded through `scripts/record-fixtures.ts`, with its `NOTE.md`. New sets:

| Set | Holds | Made with |
|---|---|---|
| `dash-served` | a configuration served by the stand-in engine: status with endpoint and capabilities, services with offers, residency, store, keys, settings, the stream with `status`, `services` and `sample` events, a service stopped and started, a model unloaded and loaded | F12's path test with the stand-in (F12 §9.12) |
| `dash-measured` | benchmark records of three runs, a benchmark started from the route and its operation | the stand-in through the real endpoint (as `apps/web/testdata/measured/`) |
| `dash-usage` | thirty days of usage and of history | F18's development source (`AR-F18-F14-1`) replaying recorded counters |
| `dash-gpu` | the live and the history series of a machine with graphics processors | F18's development source replaying **recorded vendor readings** — text a real tool printed on a real card, kept by F02/F18 as test fixtures — never typed figures |
| `dash-settings` | the settings document, each change, a managed setting, the update document with one available, sharing on and off with its preview and receipts | F12's and F17's path tests |
| `dash-refusals` | a write refused for each of `conflict`, `not_found` and `bad_request`; a feature not served | the same |

A figure in a fixture that no machine produced is the one thing that must not happen here: a chart that has
only ever drawn typed numbers has not been tested.

**D-F14-24 — "Done" means it ran, in the browser and in the desktop window.** A page is done when the real pair
— `fire serve` serving the built page, and a browser on it — has shown its real documents and its live events,
and every act of the page has been carried out against that server and its effect seen. The milestone's exit
demo — "every dashboard page shows live data" — is seen on a Windows machine in a real browser and in F16's
window, with the real engine for the endpoint's pages and the stand-in for the acts that would otherwise need a
model removed or a service stopped on purpose; the GPU page is seen with replayed readings, and live on a machine
with a graphics card once a test machine with one is there.

### Decisions of the built pages (M7)

**D-F14-25 — The rule opens an area once.** The frame reads the status once when the page has its session and
opens the area D-F14-1's rule gives for it; from then on the area changes only when the person chooses another,
from the frame's navigation or from a dashboard button that opens Setup. *Reason:* a page that moved from the
dashboard to Setup under a person's hands — because a run started in a terminal began to wait — would lose their
place; the tray and the notifications of F16 are what tell a person that Setup needs them. One area is drawn at a
time, so the application still holds one event stream.

**D-F14-26 — A run's `service_state` event reads the services again where no `services` event comes.** Until
the server names `status_events` (`AR-F12-F14-3`), the Services page reads `GET /fire/v1/services` again when a
run says a service changed state — an event saying the document changed, as D-F14-7 asks — and on nothing else.

**D-F14-27 — The urgent alert is announced by `role="alert"`.** The polite region of F13's structural test
(A-F13-29) stays the page's only `aria-live` region; the one assertive announcement D-F14-22 asks for — an alert
that a model stopped answering — is a `role="alert"` element, which a screen reader announces at once without
the page naming a second live region.

**D-F14-28 — The parts of `fire-v1` that the server does not describe yet are typed from this spec's shapes.**
Such a member is read through a view type written from §6.2, and the view type goes when the generated type
carries the field. An act is never drawn before its route is in the generated table (plan §2). `Status.alerts`
(`AR-F12-F14-2`) is generated (F12 D-F12-132), so it needs no view type.

**D-F14-29 — A model file is removed by undoing the run that fetched it.** The store has one way to remove a file:
applying an undo record (F04 D-F04-26), and a removal of the Models page would be a second. So the store's document
offers no `remove`; it lists, for each file, the runs whose undo would remove it, and the page says that a file is
removed on Runs, by undoing such a run with "also remove the model files". `AR-F05-F14-1`'s removal stays F05's.

**D-F14-30 — Settings change by `POST`.** Every writing route of the server is a `POST` with a closed body
(D-F12-57); `PATCH /fire/v1/settings` of `AR-F12-F14-8` is `POST /fire/v1/settings` with the same closed body of
names, each optional and at least one.

**D-F14-31 — An engine instance's acts are its model's load and unload.** Start, stop and restart go through the
residency manager (F12 D-F12-135), so a stop holds as an unload does and the page follows the result on the
services and residency documents.

**D-F14-32 — The allowed web origins are drawn, not changed, until the endpoint answers them.** `cors_origins` is
not writable until F11 answers a web page's cross-origin request; keyless access is built and changed on Connect,
turning it on confirmed.

**D-F14-33 — Sharing is recorded without an envelope or a receipt until an ingest answers.** `dash-settings` is
recorded on the stand-in, whose one benchmark record is held back (`REQUIREMENT_NOT_HELD`), under a release of
development trust, by a build that names no open ingest (F18 D-F18-21): its preview has no envelope, its receipts
are empty, and a send ends `sharing_unavailable` with `INGEST_NOT_OPEN`. The sharing tests run over that: the
blocks drawn are the envelopes' bodies, exactly, which is none; each record held back is drawn with its code; the
receipts' order is the document's, which is empty. An envelope's bytes and a receipt are recorded into the set once
an edge ingest answers a release of built-in trust, and the same tests then hold them.

**D-F14-34 — Usage is a list of days, each a group of facts, and no box scrolls.** The page reads at 320 pixels
without scrolling sideways and lays nothing out as a wide table (F13 D-F13-14, *Width*), so the eight figures of a day and model
are drawn as one group of facts — side by side where there is room, stacked at 320 pixels — in the document's
order, with the quantiles the document states named (median, 95th percentile). The chart of requests per day, and
its table of two columns, are drawn with `parts/chart`.

**D-F14-35 — The benchmark records are the setup view's table until the rest of Benchmarks is built.** Benchmarks draws `GET
/fire/v1/benchmarks` live through F13's `BenchFigures` (D-F14-4: no second drawing of what the setup view draws),
with how many the file holds as the document states it. Each record's conditions, the comparison of two to four,
and "Run a benchmark" are not built yet; the last waits on a route that starts one, and says that it is not served
(`benchmarks_write`) until a Fire names it.

**D-F14-36 — Fire's own update is drawn from F17's document, its acts only where offered.** The "Fire" part of
Settings reads `GET /fire/v1/update` where `update` is named: the release running, the channel, the mode, whether it
checks by itself, the last check and its failure as the server's own sentence and code, how it was installed, an
update in progress, the last attempt, and the release available with what applies to it. "Check now" is drawn
where `offers` holds `check` (`POST /fire/v1/update/check`, an operation followed on the stream) and "Install" only
where it holds `apply` and a release is available, confirmed, sending the sequence the person was shown. F17's
document carries no release notes; none are drawn.

**D-F14-37 — A chart's gaps are the server's missing moments, and its table is a disclosure.** F18 leaves out a
moment it has no figure for (D-F18-7), so `parts/chart` breaks a line where two moments are more than a step and a
half apart, and a row of the table says "not reported" where one series has a moment another has not; the table
holds the document's points and nothing else, merged in time order as they come (no sort). The table sits under
the picture in a disclosure ("The readings as a table"), open by itself when the series is too long to draw: a day
of minutes is 1 440 rows, which no one reads past on a phone, and the disclosure is in reach of the keyboard and
the screen reader all the same. The ranges are three buttons with `aria-pressed`; choosing one reads each chart
once, with its own `from` and `to`, and `sample` events grow only the fifteen minutes. Usage draws requests per day
as bars, one per model, with days written as the document writes them. A machine with no graphics processor says
so; no recorded machine has none, so that sentence is tested in `dash-gpu`'s turn.

**D-F14-38 — A refused act keeps Fire's answer in view; only the status is read again.** After an act the page
reads every part it shows again (D-F14-8), and a part is drawn anew from a new answer (keyed), so a refusal drawn
beside the act would be gone the moment it arrived, as `dash-refusals`' tests show. A refusal is Fire's answer
before it changed what the part shows (every refusal `dash-refusals` records is of that kind), so after one the
page reads only the status — what Fire is doing now, such as the operation a `conflict` names — and the part, with
Fire's sentence and codes beside the act, stays. A taken act reads everything again, as D-F14-8 says.

**D-F14-39 — What each model holds is read again when an instance changes; one stream of samples asks nothing.**
D-F14-7's table gains a row: a `services` or `service_state` event makes Models and Services read
`GET /fire/v1/residency` again — the event carries the instances, not what each holds, and without it a model
would be left `starting` after it was ready. `sample` events ask nothing: `dash-stream` holds one
stream's whole lifetime (fifteen minutes, its `lifetime_s`, with its samples), and A-F14-14 is tested over it on every
page. An hour is four such lifetimes; each new stream is read again once on opening (D-F13-19), by design.

**D-F14-40 — An open log stays open while the instances are drawn again.** A card is drawn anew from every new
document of the instances — a `services` event's or a read's (keyed, as D-F14-38 says) — so D-F14-12's log, kept
as its card's own state, would close itself at the next event: opened while the instance is still starting, it
would never show once the instance is ready and its card drawn again. F20's browser suite checks it at 1470 pixels
(`journey.spec.ts`, "a service stopped and started, live, and its log"). Which logs are open is the page's, by
`service_id`; a card drawn anew draws its open log
again, and reads it again — the instance changed, so its newest lines may have. D-F14-7's table gains that row: a
`services` or `service_state` event reads an open log again, and only an open one. Closing still drops the lines
(D-F14-21), and a closed log stays closed when the list is drawn again.

## 5. Per operating system

The dashboard is a web page and behaves the same wherever its engine runs. What differs is the engine:

| | Windows | Linux | macOS |
|---|---|---|---|
| In a browser | current Firefox and Chromium-based browsers | the same | the same and Safari |
| In the desktop window (F16) | WebView2 (Chromium) | WebKitGTK 4.1 | the system's WebKit |
| Oldest engine the build must run on | — | WebKitGTK of the glibc floor's distribution (D-F17-2: Ubuntu 22.04) | Safari of macOS 14 |
| What the GPU page draws | what F18 samples there | the same | the same |

The build's JavaScript target is set to the oldest engine above, and a test reads the built file for syntax
newer than that target. **Not on a platform, on purpose:** nothing. **Unproven here, for want of a test
machine:** the page in WebKitGTK and in Safari or WKWebView; the GPU page with live readings of any vendor's card;
VoiceOver and Orca (D-F13-49).

## 6. What the dashboard asks of other specs

Requests are numbered `AR-<receiving spec>-F14-n`, so that specs writing requests at the same time cannot
collide. Each is for the receiving spec to take up in its own text and code; until then the part that needs it
is drawn as "not served" (D-F14-5). The shapes below are proposals: where the receiving spec writes another
shape, the dashboard draws that one.

### 6.1 The features each part needs

| Part | Feature (`api_features`) | Route | Asked by |
|---|---|---|---|
| Overview, endpoint | `capabilities` | `GET /fire/v1/capabilities` | `AR-F12-F14-1` |
| Overview, alerts | `alerts` | `Status.alerts` | `AR-F12-F14-2` |
| Live status and services | `status_events` | events `status`, `services` | `AR-F12-F14-3` |
| Services, acts | `services_write` | `POST /fire/v1/services/{service_id}/start\|stop\|restart` | `AR-F12-F14-4` |
| Services, log | `service_logs` | `GET /fire/v1/services/{service_id}/logs` | `AR-F12-F14-5` |
| Models, store | `models`, `models_write` | `GET /fire/v1/models`, `POST /fire/v1/models/{model}/remove` | `AR-F12-F14-6` |
| Models, served | `residency` | `GET /fire/v1/residency`, `POST …/load`, `…/unload` | F11 D-F11-58 (M6); a session: `AR-F11-F14-3` |
| Benchmarks | `benchmarks`, `benchmarks_write` | `GET`, `POST /fire/v1/benchmarks` | `AR-F12-F14-7` |
| Settings, Connect | `settings`, `settings_write` | `GET`, `PATCH /fire/v1/settings` | `AR-F12-F14-8` |
| Settings, updates | `update` | `GET /fire/v1/update`, `POST …/check`, `POST …/apply` | `AR-F12-F14-9` |
| Settings, sharing | `sharing` | `GET`, `POST /fire/v1/sharing`, `GET …/preview`, `GET …/receipts` | `AR-F12-F14-10` |
| GPU and system | `telemetry_series`, event `sample` | `GET /fire/v1/telemetry/series` | `AR-F12-F14-11`, `AR-F18-F14-1`, `AR-F18-F14-3` |
| Usage | `usage` | `GET /fire/v1/usage` | `AR-F12-F14-11`, `AR-F18-F14-2` |
| Runs, keys, kb, brain, undo | as F12 §4 and §9 | — | — |

### 6.2 To F12 (the local API)

- `AR-F12-F14-1` **`GET /fire/v1/capabilities`** (architecture §13): what this machine serves now, for the
  person and for a controller alike. `{ "models": [{ "slot", "model", "service_id", "routes"[], "residency",
  "serving", "reason"?, "context", "estimate"?, "measured"? }] }`, in the order of `active.json`. `estimate` is
  the chosen candidate's typed estimate from the review of the run that published the configuration, as stored;
  `measured` names that run's newest benchmark record for the model (`run_id` and its position in
  `bench/results.jsonl`) and carries the record's figures as stored. Built by one function of
  `fire_server::documents`, which `fire status --json` also prints (D-F12-30); F06 and F11 say which fields.
- `AR-F12-F14-2` **`Status.alerts[]`**: `{ "code", "sentence", "since", "subject"? { "kind", "id" } }`, each
  raised by the spec that knows the condition, in the order raised; codes in capitals like every reason. At
  least `PROFILE_CHANGED` (while `setup.rerun` is present, with its reason word, D-F12-66: one word for one
  condition), `MODEL_DEGRADED` and `MODEL_NOT_SERVED` (F10, F11),
  `KB_EXPIRES_SOON` and `KB_EXPIRED` (F03, with the knowledge base's own notice period), `FIRE_UPDATE_AVAILABLE`
  (F17), `ENGINE_UPDATE_AVAILABLE` (`AR-F09-F14-1`). A threshold behind an alert is the knowledge base's or the
  owning spec's, never the page's (D-F14-6). `fire status` prints them.
- `AR-F12-F14-3` **Two events of the server's own**, beside F12 D-F12-64's: `status` — the whole `Status` each
  time any field but a moment changes; `services` — the whole services document each time an instance's state,
  restarts or last exit change. Both carry what the resource would answer, nothing more (D-F12-28's rule). The
  stream also carries F18's `sample` unchanged (`AR-F18-F14-3`).
- `AR-F12-F14-4` **Starting, stopping and restarting a service**: `POST /fire/v1/services/{service_id}/start`,
  `/stop`, `/restart`, no body, through the `Host` to the thread that owns the engines (D-F12-39, D-F12-57);
  `{service_id}` checked against F10's pattern as `{run_id}` is against F01's (D-F12-21); `200` with the
  service's status once the thread has acted, or `202` with an `Operation` of kind `service` where a start
  waits for readiness. A stop made by a person holds until a person starts it or `fire serve` starts again
  (D-F12-43), as an unload does (F11 D-F11-58). Refused `409 conflict` / `SERVICE_NOT_IN_STATE` when the
  instance is not in a state the act applies to, and `OPERATION_IN_PROGRESS` while a run is carried (D-F12-68).
  `ServiceStatus` gains `offers[]`. The command a person types is F15's (`AR-F15-F14-1`).
- `AR-F12-F14-5` **`GET /fire/v1/services/{service_id}/logs`**: `{ "lines": [...], "truncated" }`, the newest
  200 lines of `services/<service_id>/logs/engine.log` (F10 D-F10-22: captured, bounded, already redacted),
  each line as it is in the file, never parsed. A session may read it, as it may read the port.
- `AR-F12-F14-6` **The store**: `GET /fire/v1/models` — F05's inventory as `fire models list --json` prints it
  (`AR-F05-F14-1`), each model with `offers[]` (`load`, `unload` for an on-demand one, `remove` for one no slot
  serves); `POST /fire/v1/models/{model}/remove`, no body, `202` with an `Operation` of kind `remove`, refused
  `409 conflict` / `MODEL_IN_USE` while a slot of `active.json` names it. `{model}` is the catalogue's id,
  checked against the knowledge base's pattern for one. The residency document's instances gain the same
  `offers` (`load`, `unload`), and its three routes take a session as well as the admin token (`AR-F11-F14-3`).
- `AR-F12-F14-7` **Benchmarks**: `GET /fire/v1/benchmarks` — `{ "records": [...], "total" }`, the newest 500
  records of `bench/results.jsonl` across runs, in the order written, each line's bytes as stored
  (D-F12-26, the rule of D-F12-51); `POST /fire/v1/benchmarks` with `{ "model" }` — a model the endpoint serves
  now — `202` with an `Operation` of kind `bench`, carried by `fire bench`'s own function (F06, F15); refused
  `409 conflict` / `MODEL_NOT_SERVED` for a model not served, and `OPERATION_IN_PROGRESS` as any operation.
- `AR-F12-F14-8` **Settings**: `GET /fire/v1/settings` — a typed view of what a person may set:
  `models_dir`, `models_dir_free_bytes`, `download_rate`?, `endpoint.keyless_loopback`, `endpoint.cors_origins[]`,
  `updates.mode` (F17's, D-F17-38), `service.at_sign_in`, each with `writable` and, where F19 holds
  it, `managed: true`;
  `PATCH /fire/v1/settings` with a closed body of those names, each optional and at least one, each applied by
  the function of its owner (F05, F11, F17) and refused by that owner's rule (`400 bad_request` /
  `BODY_INVALID` for a value of the wrong shape, `409 conflict` / `SETTING_MANAGED` for a managed one). `listen`
  is not in it (D-F14-18). The command is `fire settings show|set` (`AR-F15-F14-1`).
- `AR-F12-F14-9` **Fire's own update** (F17): the routes F17 defines for checking and applying
  (D-F17-46: `GET /fire/v1/update`, `POST /fire/v1/update/check`, `POST /fire/v1/update/apply` with
  `{ "sequence" }`, under the admin token or a session), with the apply an `Operation` of kind `update`,
  `offers` on the update document, and `Status.state` `updating` while it runs. Listed here so that the page
  and the shell (F16) read one document.
- `AR-F12-F14-10` **Sharing** (F18): the switch, the exact next payload as bytes, the receipts — F18's
  documents behind routes of this server, the preview served as text exactly as it would be sent.
- `AR-F12-F14-11` **Series and usage** (F18): `GET /fire/v1/telemetry/series` and `GET /fire/v1/usage` with
  their query parameters checked as D-F12-27's are (each declared, each a word of the contract or a match of
  its pattern, `QUERY_INVALID` otherwise).
- `AR-F12-F14-12` **One rule for what may be pressed**: every document that describes something a person can
  act on carries `offers[]`, the acts the server would accept for it now, in a fixed order per kind — the rule
  F12 D-F12-65 made for the setup run, extended to services, models, keys, the update and settings.

### 6.3 To F18 (telemetry)

- `AR-F18-F14-1` **A series document** for the dashboard: `GET /fire/v1/telemetry/series?range=live|day|month`
  → `{ "range", "step_s", "from", "to", "series": [{ "metric", "unit", "device"? { "id", "name" }, "volume"?,
  "points": [[moment, value | null], …] }] }`, the metrics of architecture §15 (busy, memory used and total,
  temperature, power per graphics processor; processor busy; memory used and total; free space of the models'
  volume), from the day files and roll-ups, reduced by the server to a step it chooses per range (proposal:
  10 s live for 15 min, 5 min for a day, 2 h for thirty days); a reading the system did not give is `null`.
  And a **development source** that replays recorded readings — the vendor tool's own output kept as test
  fixtures — accepted only on a release trusted for development, as `--os-standin` is (D-F15-30), so that a
  GPU's charts are recorded from a real server without a card here (D-F14-23). F18
  (D-F18-7) writes another shape — one series per request, `?metric=&key=&from=&to=`, at most 2 000 points, a
  missing reading left out rather than `null`; the dashboard then asks each chart's series by `from` and `to`
  and draws a point missing at the stated step as the gap a `null` is here. The development source is asked of
  F18 either way.
- `AR-F18-F14-2` **A usage document**: `GET /fire/v1/usage` → `{ "days": [{ "date", "model", "requests",
  "errors", "prompt_tokens"?, "completion_tokens"?, "ttft_ms"? { "p50", "p95" }, "tg_tps"? { "p50" } }],
  "kept_days" }`, in date order then the order of `active.json`; a count no engine stated is absent.
- `AR-F18-F14-3` **The `sample` event**: each sampling period, the newest point of each live series in the
  shape of `AR-F18-F14-1`, so that the live charts grow without a request.
- `AR-F18-F14-4` **The sharing documents** of `AR-F12-F14-10`, with the preview kept as the exact bytes F18
  would send next.

### 6.4 To F11, F05, F09, F13, F15

- `AR-F11-F14-1` **Access without a key** (Q-F11-2, M7): the setting `endpoint.keyless_loopback`, off by
  default; when on, a data-plane request that carries neither an `Origin` header nor a `Sec-Fetch-Site`
  header — a program, not a browser — may omit its key. A browser leaves `Origin` out of a plain `GET` (whose
  answer another origin cannot read) but sends it with every `POST`, and current engines send `Sec-Fetch-Site`
  with every request; asking for both to be absent is the narrower door. A request with either header always
  needs a key, whatever the setting, and the `Host` check of D-F12-6 still runs first. F11's test sends each
  header alone and both, with the setting on and off.
- `AR-F11-F14-2` **Origins allowed on the data plane** (Q-F11-4, `AR-F11-1` of F12 §9.6): the setting
  `endpoint.cors_origins[]`, exact `scheme://host[:port]` strings, never a wildcard, never `null`; an allowed
  origin is answered with CORS headers on the data plane only, and still needs a key.
- `AR-F11-F14-3` **A session opens the residency routes**: `GET /fire/v1/residency` and
  `POST /fire/v1/models/{model}/load|unload` (D-F11-58, admin only there) take a session as well as the admin
  token — the reasoning F12 D-F12-63 gave for the key routes: a session is opened only by a launch token the
  admin token minted, so it is the person at this machine, as the admin token is.
- `AR-F05-F14-1` **The store's inventory as a document** `fire models list --json` prints: per model its files
  with sizes, `origin` (`downloaded`, `adopted`), its licence, `served_by[]` (slots) and `kept_by[]` (runs), and
  the store's `total_bytes` and its volume's `free_bytes`; and "remove" as one function (`AR-F05-6`) that
  refuses a model a slot serves and, for an adopted one, removes Fire's link and never the other tool's file.
- `AR-F05-F14-2` **A changed models folder applies to new downloads**; the models already kept stay where they
  are and are still found, and the settings document says so. It presupposes the store outside the state root
  that F05 left for later (`Config::models_dir`, Q-F05-8, F05 §10.1); until that is built, the settings
  document marks `models_dir` not writable.
- `AR-F09-F14-1` **`ENGINE_UPDATE_AVAILABLE`**: when the release in use pins a newer build of an engine than the
  one a served configuration was installed with, an alert naming the service; applying it is a run, offered in
  Setup.
- `AR-F13-F14-1` **The frame, and the components the dashboard reuses**: `src/App.tsx` (or F13's equivalent)
  draws the header with the two areas and opens one by D-F14-1's rule; F13 exports the components D-F14-4
  lists; `src/shared` keeps the client, the stream, the session, `format.ts` and the catalogue for both.
- `AR-F15-F14-1` **The commands behind the acts** (F12 D-F12-58: a page can do what a person at the terminal
  can): `fire engines start|stop|restart <service_id>`, `fire models list|load|unload|remove <model>`,
  `fire bench <model>` as a command a server's `Host` can call, `fire settings show|set <name> <value>`, and
  F17's and F18's commands for updates and sharing — each the one function the route calls.

## 7. Acceptance criteria

Every criterion is a test, or a recording with its note. "The real pair" is the built `fire` serving the built
page, and a browser or F16's window on it.

- **A-F14-1** `pnpm --filter ever-fire-web typecheck`, `test` and `build` pass; `solid-js` is still the only
  entry of `dependencies` (D-F14-3).
- **A-F14-2** (D-F14-1, D-F14-2) Over every recorded status, the area opened is the rule's; choosing a page
  moves focus to its heading and marks it `aria-current`; no module under `src/dashboard` writes `location` or
  `history`, and the session module's test of A-F13-21 still passes with the dashboard mounted.
- **A-F14-3** (D-F14-6, D-F14-22) The sources under `src/dashboard`, generated files aside, hold none of the
  forms D-F14-6 lists, no knowledge-base identifier, no `Authorization`, no browser storage, no `EventSource`,
  no markup set from a string, and no sentence outside the catalogue.
- **A-F14-4** (D-F14-4) No module under `src/dashboard` defines a component that renders a review, a plan, a
  candidate, a brain card or an endpoint card; the Runs page draws a recorded run with F13's components, and the
  text of a run drawn in either area is the same, word for word.
- **A-F14-5** (D-F14-5) For each feature of §6.1: with the feature named, the part draws its recorded
  document's values; without it, the part draws its one sentence and makes no request; before the status is
  known, it says nothing of what is served.
- **A-F14-6** (D-F14-8, D-F14-9) Over every recorded document with `offers`: a button exists for exactly the
  acts offered, in the document's order; each act replayed (D-F13-53) sends exactly the recorded route and
  body after its confirmation, and nothing before it; `Cancel` and `Escape` send nothing and give focus back;
  an accepted act is drawn as asked until the recorded event says what came of it.
- **A-F14-7** (D-F14-10) From `dash-served`: the overview draws the state, the endpoint, each model's served
  context, the measured figure after its basis and beside the estimate with its evidence, and every alert of
  the recording with its sentence and code; an alert of the table opens its place; an unknown code opens
  nothing.
- **A-F14-8** (D-F14-11, D-F14-12) From `dash-served`: the residency and the store drawn in their documents'
  order with their totals as stated; "Remove" only where offered, and a refused removal drawn as the server's
  `MODEL_IN_USE`; each service with its moment, restarts, last exit, confinement and claim; the log read only
  when asked and gone from the page when closed.
- **A-F14-9** (D-F14-13, D-F14-20) From `dash-gpu` and the `sample` events: each series drawn with its unit
  and its device's name; a `null` is a gap and "not reported" in the table; each `sample` event extends the live
  chart and its table and causes no request; the three ranges read the three recorded documents; a machine with
  no graphics processor draws the probe's sentence. The table's values equal the document's, point for point.
- **A-F14-10** (D-F14-14) From `dash-usage`: every day and model of the document in its order; an absent count
  is "not counted"; the page's sentence about content is present.
- **A-F14-11** (D-F14-15) From `dash-measured`: every record in order with its conditions; ticking two to four
  draws them side by side with no derived figure; a benchmark started from the page is the recorded `POST`, its
  operation is followed, and the records are read again when it ends.
- **A-F14-12** (D-F14-17) From `dash-served`: a key made is shown once and in the commands, and gone after the
  page is left; revoking is confirmed and sends the recorded request; the two endpoint settings are drawn with
  their sentences and changed through `PATCH /fire/v1/settings` as recorded; a refused origin is drawn as the
  server's refusal.
- **A-F14-13** (D-F14-18, D-F14-19) From `dash-settings`: each part reads its document and changes only through
  its route; a managed setting offers no change; the sharing preview is the recorded bytes, character for
  character; the update is checked and installed as recorded.
- **A-F14-14** (D-F14-7) While the recorded stream plays, the page makes a request only where the table of
  D-F14-7 says so; a count of requests during a recorded hour of `sample` events is nought.
- **A-F14-15** (D-F14-21, D-F14-23) No fixture holds a token, a key's text, or a path other than the models
  folder of the settings document; every recorded body validates against the schema the OpenAPI document gives
  for its route; every set has its `NOTE.md`; `dash-gpu`'s note names the recorded readings it replays and the
  machine they came from.
- **A-F14-16** (D-F14-22) The structural accessibility tests of A-F13-29 pass over every page; every chart has
  its table with a caption; the pseudo-language renders every page at 320 CSS pixels without scrolling
  sideways; the contrast test passes over the chart colours in both themes.
- **A-F14-17** (D-F14-24, the exit demo) With the real pair on a Windows machine, in a real browser and in F16's window:
  every page shows its documents and its live events from a served configuration; a service stopped and
  started, a model unloaded and loaded, a key made and revoked, a benchmark run, a setting changed and changed
  back, sharing turned off and on, and an update checked, each seen to take effect through the events. The
  recording and its note are the evidence. The GPU page live on a card waits for a test machine with one.
- **A-F14-18** (D-F14-40) From `dash-served` with its recorded stream: a log opened on Services stays open, and is
  read again, when a recorded `services` event draws the list anew, and when a recorded `service_state` event
  arrives alone; closed, it stays closed through the next one and nothing
  is read for it (`src/dashboard/services.test.tsx`).

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F14-1** | Should a dashboard page have an address of its own, for a bookmark and the back button? | No (D-F14-2). Revisited if the session survives a reload (Q-F12-14), which is what would give an address something to open. |
| **Q-F14-2** | Should the runs list be drawn newest first? | It is drawn in the server's order with a link to the newest (D-F14-16). The order is the server's to change: a `GET /fire/v1/runs` that answered newest first would be drawn as it came. |
| **Q-F14-3** | "Plan with this model" opens Setup with the model chosen. Is carrying the person's pick from one area to the other a decision of the page? | No: it is the person's choice, carried as it was made, and Setup sends it only when the person goes on there (F13 D-F13-33). |
| **Q-F14-4** | The architecture's Connect page has "ready-made settings for common clients". Should it name client applications? | No. The page shows what any client of the common chat-completions API shape needs — the address, a key, a model's name — and the commands of F12 D-F12-67. Naming other companies' products is a brand and trademark question. |
| **Q-F14-5** | Should the dashboard show a figure for a model's speed now, from usage, beside the benchmark's? | It shows usage's daily quantiles on the Usage page and the benchmark on Overview, each with its own basis, and never one as the other. A figure from live traffic depends on what was asked; a benchmark is a measurement under stated conditions. |
| **Q-F14-6** | The architecture lists "estimate vs measured" on Models. | Drawn on Overview from `capabilities`, beside each other with the evidence first (D-F14-10), and on Benchmarks per record. Models shows the store, which holds files, not measurements. |
| **Q-F14-7** | Should the page warn before a person turns off the last key a running program uses? | No: the page cannot know which program uses which key. Revoking is confirmed, and the confirmation says that a program using the key will be refused from then on. |
