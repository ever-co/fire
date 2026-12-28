# F13 — Setup view

**Status:** written for M2, and built as written: one SolidJS application in `apps/web` that shows, read-only,
what the local server says about this machine and what Fire would do — the status, the machine and its
hardware class, the knowledge base, the brains, the catalogue as it is and as it is judged for this machine,
the runs and a run's plan **as `fire plan` prints it**, and what a run is doing as it does it. **Not built in
M2**, each named in §2: approving or editing anything, progress, charts, the timeline, the dashboard pages, the
desktop shell, and the built assets inside the server. §6 says what the other specs deliver and what is
still asked of them. **M5's part — the view complete, so that a person completes setup in the browser — is
§9**; where it replaces an M2 decision it says so by number.

**Owns:** `apps/web` (its `src/setup` and `src/shared`; `src/dashboard` is F14's).
**Depends on:** F12 (the server and its OpenAPI document). Nothing else: the view never reads a file of the
state root, the knowledge base or another crate.

## 1. Why

A person who has never run a model on their own machine has to be able to read what Fire found and what it would
do, and to see why a model was left out, before anything is downloaded. The command line prints that; the
browser has to show the same thing, and it has to be the same thing in fact, not a second opinion.

Two parts that agree on a name and disagree on its meaning can each pass their own tests. A view is where that
goes wrong most quietly: it is the last reader of every document, and
a view that works out anything for itself — whether a model fits, which candidate comes first, what a number's
unit is — becomes a second estimator that nobody tests against the first. So the rule of this spec is the
architecture's, taken literally: **the view holds no decision logic and no engine, model or hardware knowledge.
It renders the documents the local server gives it**, and where the server does not give it something it says
so in plain words instead of working it out.

## 2. Scope

**In (M2).** One page, read-only. The status of this Fire and the channel it was built for. The machine as the
probe described it. The knowledge base in use. The brains and which of them this machine can run. The catalogue
of the release in use. The runs of the state root and, for one run, its record, its plan and the newest lines
of its journal. The event stream, held open and shown. The intent picker and the model picker, in the layout,
saying that this build cannot rank again. Every unhappy state of §4.6, drawn. The development forwarder that
lets a page under development reach the server without the server's checks being loosened.

**Not in M2, on purpose.** Each of these is a decision, not an omission:

| Not built | Why not now | Comes with |
|---|---|---|
| Approving, editing or cancelling a plan; any request that changes something | the server is read-only by construction (D-F12-20) | M3, M5 |
| The timeline and the canvas cards of architecture §14.1, progress, benchmark and tuning charts | nothing runs yet, so there is nothing to time or chart | M3, M5 |
| A plan made from the page: moving the intent asks Fire a question, and makes no run | a run needs the writer's lock and the first request that writes (F12's writing routes) | M3 |
| The dashboard pages | F14 | M7 |
| The desktop shell | F16 | M7 |
| The built assets inside the server | F12's (D-F12-53); until then the view is served by its own development or preview server | M5 |
| Handing a page its own session | F15's `fire open` and F16's shell (Q-F12-3); in M2 the page holds no credential at all (D-F13-11) | F15, F16 |
| Any language but English | the interface text is Fire's own and is localised by Fire; the text lives in one module so that it can be | M5 |

**Out, always.** Deciding anything. What a machine profile, a knowledge-base status, a catalogue entry, a plan,
an estimate or an event *is* belongs to the spec that defines it; this view shows those documents and defines
none of them.

## 3. What the server lets a page do

F12 is a security boundary, and this view is built inside it rather than around it. Nothing here needs a check
of the server relaxed; if something cannot be done within the checks, that is a finding for F12, not a change
to make there.

| The server's rule (F12) | What the view does |
|---|---|
| A page on another port is another origin and is refused, `403` (T5) | The page only ever talks to its own origin. In development that origin is the development server, whose forwarder sends `/fire/v1` on to Fire with **Fire's own `Host` and no `Origin`** (D-F13-10) |
| No `Access-Control-*` header is ever sent (D-F12-8) | The view never makes a cross-origin request, so it never needs one |
| A token is accepted in the `Authorization` header only; a credential in an address is refused, `400` (D-F12-12) | The browser's code holds no token and builds no address from anything but a route and a run id the server itself wrote (D-F13-11, D-F13-12) |
| The stream cannot be read with `EventSource`, which cannot send a header | The stream is read with `fetch` and a stream reader (D-F13-9) |
| Every resource answers `GET` only; a request with a body is refused | The view sends `GET` and nothing else, never with a body |
| A route takes only the query it declares; anything else is `QUERY_NOT_ALLOWED` | The view sends a query only of the parameters a route declares in the contract. No route declares one today |
| Within a version, documents only gain fields and `api_features` only gains names | Unknown fields are ignored; a feature is asked for by name, never guessed from a version (D-F13-8) |

## 4. Decisions

### The application

**D-F13-1 — One SolidJS application, one page, no router and no store.** `apps/web` is a Vite project in
TypeScript. M2 is a single page with sections and links to them; which run is shown is a signal. A router, a
state library and a component kit each solve a problem this page does not have, and each is a dependency that
would have to be justified again every release.

**D-F13-2 — One run-time dependency.** What ships to the browser is `solid-js` and this repository's own code.
Everything else is a tool that runs on a developer's machine or in the gate:

| Package | Licence | Why it is here |
|---|---|---|
| `solid-js` | MIT | the stack the architecture names (§14); the only code besides ours that reaches the browser |
| `vite` | MIT | the development server the forwarder lives in, and the production build |
| `vite-plugin-solid` | MIT | compiles Solid's JSX; the one supported way to build Solid with Vite |
| `typescript` | Apache-2.0 | the type check, which is what holds the view to the server's contract |
| `vitest` | MIT | the tests; it runs them through the same Vite configuration that builds the view |
| `happy-dom` | MIT | a document for component tests to render into, without downloading a browser |
| `ajv` | MIT | checks every recorded document against the schema the OpenAPI document gives for its route (A-F13-4) |
| `@types/node` | MIT | types for the forwarder and the scripts, which run in Node |

Considered and left out, with the reason:

| Left out | Why |
|---|---|
| A package that generates types from an OpenAPI document | The maintained one requires a TypeScript major two behind the current one, and brings some twenty packages for a document of 152 schemas that use nine constructs. The generator here is ours, small, and stops on anything it does not know (D-F13-3) |
| A testing library for Solid, and a matcher library | Rendering into a document and reading it back with the platform's own selectors is enough for this page |
| The larger browser-like test environment | Several times the dependencies of the one chosen, for behaviour these tests do not touch |
| A router, a state library, a data-fetching library | D-F13-1 |
| A component kit, a CSS framework, an icon set, a web font | Plain semantic elements and one stylesheet meet the quality bar, and none of them may be fetched at run time anyway (D-F13-13) |
| A library for server-sent events | They read the stream with `EventSource` or wrap `fetch` in more than the forty lines the framing needs |

A new dependency is added to this table in the same change that adds it, with its licence and its reason.

**D-F13-3 — Types and vocabulary are generated from the server's OpenAPI document; nothing about a document is
written by hand.** `scripts/generate-api.mjs` reads `crates/fire-server/openapi/fire-v1.json` and writes two
files under `src/shared/api/`:

- `fire-v1.gen.ts` — one type per schema and one entry per route, with the document each route returns;
- `vocabulary.gen.ts` — for every closed vocabulary of the document (the intents, the evidence levels, the
  safety classes, the run states, …), its words **in the server's order** and the sentence the server's own
  document gives each.

Both are checked in. A test generates them again and fails when either differs from the file on disk
(A-F13-3), so a change of the contract is a failing test here the day it is made, not a surprise in
a browser. The generator **stops** on a schema construct it does not know: an unknown keyword is an error
that names the schema, never a silent `unknown`. It has two readings that are stated rather than silent,
because the document needs them today: a reference to `#` inside a schema is read as that schema itself (§6.2),
and a member of `oneOf` that holds only `required`, `minProperties`, `maxProperties` or `not` is a constraint
on the object beside it, not an alternative shape. It was also taught, ahead of the routes that need them, a
route's query parameters and a choice among objects that share fields — the two constructs the catalogue
judged for this machine and the events of a run are written with — so that the day those reach the contract
the generator reads it.

The vocabulary is what keeps knowledge out of the view. The five intents, their order and what each means are
read from the server's document; so is what `S3` means, and what `prior` means. The view has no list of its
own to drift.

**D-F13-4 — The view holds no decision and no knowledge.** It never:

- works out whether a model fits, how much memory it needs or how fast it would be;
- orders candidates, models, brains, runs or steps: a list is drawn in the order the server gave it;
- joins one document to another to fill in a fact (a plan's file to the catalogue's row for it, say): the two
  may come from different releases, and a join that is right today is the second estimator of §1 tomorrow;
- names an engine, a model, a model family, a vendor or a brain in its source. Those names appear on the page
  only because a document carries them. A test reads the sources and fails on a knowledge-base identifier or a
  comparison against a hardware word (A-F13-9).

What the view may do is presentation: choose which fields to show, format a number with its unit, and pick
which run is open — the newest by the server's own order, until the user picks another.

### What is shown

**D-F13-5 — Each part of the page comes from one resource.**

| Part | Resource | Shows |
|---|---|---|
| This Fire | `GET /fire/v1/status` | version, commit, target, the channel it was built for, the state of setup in the server's words, that it is read-only, the machine's id |
| The machine | `GET /fire/v1/machine`, `GET /fire/v1/machine/class` | operating system, processor, memory, graphics processors, storage volumes with free space, power, the warnings the probe raised, the engines and model stores it found, and how many facts it could not read; and the hardware class (D-F13-27) |
| The knowledge base | `GET /fire/v1/kb` | the release in use, its channel, when it was compiled and accepted and when it expires, its posture in the server's words, how it was trusted, how many entries it holds |
| The brains | `GET /fire/v1/brain` | where the list came from, the brain the settings name, every brain with its licence, what it needs and its limits, and for each whether this machine meets its minimum — as the server judged it, including "could not be checked" |
| The catalogue | `GET /fire/v1/catalog` | every model of the release with its title, its brief, its slot, its licence, its context and its files (quantisation, bits per weight, size), and what could not be read |
| The runs | `GET /fire/v1/runs` | every run with its kind, its intent, its state and status in the server's words, and when it was created |
| One run | `GET /fire/v1/runs/{run_id}`, `/review`, `/plan`, `/journal` | the record; the review as the command prints it (D-F13-23), or the plan in outline where the run has no review (D-F13-6); the newest journal records, with how many the journal holds |
| What this machine can run | `GET /fire/v1/catalog/models` | the slot, the intent and the model as questions, and Fire's ranking as the answer (D-F13-24) |
| The stream | `GET /fire/v1/events` | that it is open, what `hello` said, when the last sign of life came, and a run's events as they arrive (D-F13-9, D-F13-25) |

**D-F13-6 — Where a run has no review, its plan is drawn in outline, and what an outline does not hold is
named.** A run made before reviews were kept has only `plan.json`. For such a run the view shows, per slot: the engine and its variant, the model, the file, the context, where
the memory goes per device, the estimate (D-F13-7), who made the choice in the server's words, and the reason
sentence; then the steps in order with their recipe, their safety class in the server's words, the consent
they need, what they download and how each is undone; the totals; which slots stay loaded; and whether anyone
has approved it. A plan with no steps says that it lists none.

`plan.json` is the plan in outline. It does not hold the file's quantisation, the memory plan beyond the
placement, the other candidates, or the candidates left out and why: those are the review's. The view **says
so on the page** and does not rebuild them — not from the catalogue, not from the journal.

**D-F13-7 — An estimate shows its evidence before its figures.** The level is drawn as a word and the server's
sentence for it, in text, ahead of any number: an estimate from a prior reads as an estimate. `plan.json`
keeps the figures as an open map from a metric's name to a value or a `[low, high]` pair; the contract gives
neither a label nor a unit for a name (§6.2). F06's spec fixes two names — `tg_tps`, generation speed in
tokens per second as `[low, high]`, and `tg_tps_mid`, the middle of that range — and the view labels exactly
those, from that spec. Any other name is shown as the server wrote it, with its value, and the page says that
this view has no description for it. A range whose two ends are equal is drawn as one figure and says that the
two ends are the same; the view does not guess why.

**D-F13-8 — The pickers ask; they do not decide.** The intent picker draws the five intents from the generated
vocabulary, in the server's order, each with the server's sentence. Where `status.api_features` names
`catalog_models` the pickers are live (D-F13-24). Where it does not, they are drawn disabled, and the text
beside them says that this Fire does not serve the catalogue judged for this machine, that the page does not
rank in its place, and that `fire plan` can. While the status is not known, they are disabled and say nothing
about what the server serves.

**D-F13-9 — The stream is read with `fetch`.** A reader decodes the body as server-sent events: `event`,
`data`, `id`, and comment lines, with a frame ended by a blank line, whatever the size of the chunks the
network delivers. The first frame must be `hello`, whose data is the server's `Hello`. A comment is a sign of
life and nothing else. A run's events are drawn from their types (D-F13-25); any other event is shown with
its name, its id and its data as text, marked as an event this view does not know. When the server ends a stream that has lived its time the view connects
again at once; after a failure, or while Fire is not answering or says it is overloaded, it waits one, two,
five and then ten seconds; after any other refusal it stops and shows the refusal, because asking again
cannot change the answer. Silence for longer than three heartbeats is treated as a dead stream. Leaving the
page ends the request.

### The credential

**D-F13-10 — In development the page reaches Fire through a forwarder in its own development server.** A page
served on another port is a foreign origin, and the server refuses it. The forwarder is a small handler in
the Vite server (and in the preview server, so the production build can be looked at the same way). For a
request under `/fire/v1` it opens a new request to `127.0.0.1` on Fire's port with:

- `Host: 127.0.0.1:<Fire's port>` — Fire's own, not the development server's;
- **no `Origin`**, no `Referer`, no cookie and no fetch-metadata header: none of the browser's headers is
  copied except `Accept`;
- the credential of D-F13-11.

The upstream address is the constant `127.0.0.1`; only the port can be set. The answer is passed back with
its status and its body as they are, streamed, so the event stream works through it.

F12 says that a server put in front of Fire takes the `Host` and `Origin` checks on itself, so the forwarder
makes them, in Fire's order and with Fire's meaning, before anything is sent on:

| Check | Refused with |
|---|---|
| exactly one `Host`, equal to `127.0.0.1:<port>` or `localhost:<port>` for the development server's own port, from a caller on the loopback address | `403`, `HOST_NOT_ALLOWED` |
| `Origin`, when present, is the development server's own | `403`, `ORIGIN_NOT_ALLOWED` |
| `Sec-Fetch-Site`, when present, is `same-origin` or `none` | `403`, `ORIGIN_NOT_ALLOWED` |
| the method is `GET` | `405`, `METHOD_NOT_ALLOWED` |

The development server listens on `127.0.0.1` only and sends no `Access-Control-*` header. Its own host
check stands in front of the forwarder's: a foreign host name is refused there first, in the development
server's own words and as text, which the page would draw as an answer it cannot read. The forwarder's check
is the one this spec owns and tests, and it is what answers for a name the development server lets through —
the loopback address with another port, a trailing dot, two `Host` lines.

A refusal or a failure of the forwarder's own is **not** dressed as Fire's: it is the document
`{"forwarder": {"reason", "message"}}`, never `{"error": …}`, so the view can say which of the two spoke.
Its reasons are the four above and `STATE_ROOT_NOT_NAMED`, `TOKEN_NOT_READABLE`, `SERVER_NOT_REACHABLE` and
`SESSION_REFUSED`. Each message is a fixed sentence; none is built from a request or holds a token.

**D-F13-11 — In M2 the browser holds no credential.** F12 defines how a page is meant to be given one: a
program that can read the admin token mints a launch token, the page exchanges it for a session, and the page
keeps the session token in memory. What F12 leaves open is the hand-over itself (Q-F12-3: it is F15's
`fire open` and F16's shell). M2 has neither, so there is no specified way for a page to receive a token, and
every improvised one — a token typed into a field, pasted into an address, kept in the browser's storage —
is worse than not handing it over.

So the forwarder plays both parts. It is a local process started by the user, which is who the admin token
file is for. It reads `admin.token` from the state root named by `FIRE_STATE_DIR`, asks Fire for a launch
token, exchanges it for a session at once, and from then on presents **the session token** — which can read
and can mint nothing — on what it forwards. It holds the admin token only for those two requests and keeps
neither token anywhere but in memory. When Fire answers `401` (it was restarted, or the session ran out) the
forwarder opens a new session once and repeats the request once; a second `401` is passed to the page as it
is.

What this gives up, said plainly: **while the development server runs, anything on the machine that can open
its port can read Fire through it without a token.** The checks of D-F13-10 keep other web pages out — a
cross-site request and a re-pointed host name are both refused — but a local program is not a web page. That
is the trade F12 names for a forwarder (§3 there), it holds only on a developer's machine while the
development server is running, and the forwarder is not part of what is built for release: it lives outside
`src/`, and a test fails if the built assets contain it (A-F13-12).

F12's §6.3 says "the forwarder adds nothing" and that the page presents the token. That sentence cannot be
met until a page can be handed one; this decision is the M2 answer and is recorded as Q-F13-1 for the two
specs to settle.

| | M2 (this spec) | Left to |
|---|---|---|
| Who mints the launch token | the development forwarder | F15 (`fire open`), F16 (the desktop shell) |
| How it reaches the page | it does not; the forwarder exchanges it itself | F15 and F16 (Q-F12-3): never in a query string; a fragment relies on the sixty seconds and the single use |
| Who holds the session | the forwarder, in memory | the page, in memory only — never in storage that outlives the tab |
| Which origin the page is on | the development server's | the server's own, once it serves the assets (F12 D-F12-53, M5); the forwarder then goes away |

**D-F13-12 — No token in the browser's code, by test.** The sources under `src/` and the built assets hold
no `Authorization` header, no use of `localStorage`, `sessionStorage`, `indexedDB` or `document.cookie`, and
no `EventSource`. An address the view requests is a route of the generated table, with at most a run id that
matches the server's own pattern for one, and a query only of the parameters that route declares, each value
a word of the contract's vocabulary for it or a string that matches the contract's pattern for it. A name the
route does not declare, or a value the contract does not allow, means the address is not made and nothing is
sent; the view adds no fragment. The view writes nothing to the console.

### The page

**D-F13-13 — No remote resource at run time.** The page loads from its own origin and nothing else: no web
font, no analytics, no content network, no remote image. The sources name no absolute address of another
host (A-F13-10). The production build carries a content-security policy that allows its own origin and
nothing else, so a mistake cannot fetch from outside even if a test missed it. An address that a document
carries — a licence's, a source's — is drawn as text, not as a link: the view starts no request to another
host, and in M2 offers none to click (Q-F13-9).

**D-F13-14 — Accessible by construction.**

- **Semantic elements.** One `h1`; a heading per section, in order; landmarks (`header`, `nav`, `main`,
  `footer`); lists for lists, description lists for facts, an ordered list for steps; `time` for a moment.
- **Keyboard.** Everything that can be used can be reached and used with the keyboard, in reading order; a
  "skip to the plan" link comes first; focus is always visible, with an outline that does not depend on
  colour alone.
- **Colour.** Text meets a contrast of 4.5 to 1 against its background in the light and the dark theme, and
  the theme follows the system. A test computes the ratios from the stylesheet (A-F13-11). **Nothing is said
  by colour alone**: an evidence level, a safety class, a state and a refusal are each a word, with the
  server's sentence where it has one.
- **Motion.** The page animates nothing, and says so to a browser that asks for reduced motion.
- **Width.** It reads at 320 CSS pixels without scrolling sideways: facts are description lists that stack,
  long identifiers break, and nothing is laid out as a wide table. It also fits the architecture's 1470 × 695.
- **Changes.** A region that changes after the page has loaded — the stream's state, a section that was read
  again — is announced politely, not by moving focus.

**D-F13-15 — Words.** The text a person reads is plain British English in full sentences, in the product's
own words, and lives apart from the markup so that it can be localised and checked: `src/setup/words.ts` for
the setup view's own sentences, `src/shared/words.ts` for what every part says the same way. Text from
a document — a brief, a reason, a server's refusal — is drawn as text; the view never sets markup from a
string (A-F13-9). Other products are not mentioned.

**D-F13-16 — Every number has its unit, and is formatted on purpose.** Bytes are drawn in binary units to two
decimals, as `fire plan` prints them (`2.55 GiB`), with the exact count kept in the element; a count says what
it counts; a duration says minutes; a moment is drawn in the reader's own time zone with the exact instant in
the element. A value the server left out is drawn as "not reported", never as nought.

No number reaches the page by being parsed and printed again: printing a parsed document back can change a
digit (a stored figure can lose its last digit that way). A figure is rounded by
`format.ts`, and the page says once, in its footer, how; where the server's own text is what should be shown
— the data of an event the page does not know — the text is kept as it arrived and drawn as text. The page's
code has no call that turns a value back into JSON (A-F13-9).

### Unhappy states

**D-F13-17 — Every answer is one of four, and each of the four is drawn.** A request ends as:

| Outcome | When | The page shows |
|---|---|---|
| a document | `2xx` with the route's document | the part of D-F13-5 |
| a refusal | Fire answered with its error document | **Fire's own sentence**, its `code` and, where it gave one, its `reason` — never a paraphrase. For `kb_not_synced` that sentence is the empty state: the server already says what to run |
| unreachable | the forwarder could not reach Fire, or the request did not complete | that Fire is not answering, which of the two said so, and the command that starts it |
| unexpected | anything else: not JSON, or JSON that is neither | that the answer could not be read, with its status, and nothing from its body |

The view branches on `code` and `reason`, never on a message. It treats two refusals specially and only in
what it says around the server's sentence: `kb_not_synced` (nothing has been synced: the section is empty,
not broken) and `not_found` for a run's plan (the run has no plan yet). One section failing does not blank
the others: each part reads its own resource and draws its own outcome.

**D-F13-18 — The channel is shown, and the server's answer is shown as it is.** The page always says which
channel this Fire was built for, from `status`, beside the knowledge base's own answer. On a build that trusts
no key for its channel the view shows whatever sentence the server gives, and the channel beside it; it does
not decide from the channel's name that the build cannot sync. When the server answers `kb_unavailable` with
the reason `NO_TRUSTED_KEYS`, the view shows that sentence and that reason like any other refusal.

Checked against a `fire` built with `FIRE_CHANNEL=beta` before that channel's keys were added (the recording
`beta-empty`): `status` says `beta`;
`kb`, the brains, the catalogue, the class and the judged catalogue are each `kb_not_synced`, with the
sentence that this build trusts no key for the channel it was built for — the sentence `fire kb status`
prints on the same root. The page shows that sentence, and the channel.

**D-F13-19 — The page reads when it opens and when asked.** Each part is read once when the page loads,
again when the user asks ("Read again"), and once more when the stream opens after Fire had stopped
answering, so that a page left open through a restart shows the server that is there now. M2 does not poll:
nothing changes on a read-only server except by a command in another terminal, and the person who ran it can
ask. The one thing that does change while a page is open is a run made in another terminal, and its events
say so: the runs are read again when an event names a run the page has not heard of and when a review is
ready (D-F13-25).

### The plan, the ranking and what a run does

**D-F13-22 — One candidate, one component.** A candidate of a run's review and a candidate of the catalogue
judged for this machine are the estimator's same record, and one component draws both, ranked or kept out: a
line it is known by — its rank, model, quantisation, size and context, and for a candidate kept out the codes
of its reasons — which opens to everything the document says. A test draws the same candidate from a review
and from a ranking and compares the two texts (A-F13-14). The line carries **no speed**: a speed is shown only
with its basis.

A speed is drawn in this order, and the order is the decision: the evidence level as a word with the server's
sentence; then, per device, what the prior behind the figure is — the word `derived` or `proposal` with the
server's sentence for it, how many measured rows stand behind it, whether it states a range, the prior's id,
and the measured fact it is a fraction of, named by the contract's own sentence for that fact; and only then
the figure with its unit and the depth it is for. Two ends that are one figure are drawn as one figure, with
the sentence that it says nothing about how sure it is. A candidate with no estimate says "not estimated".
The estimator's notes are listed beside the candidate, under a line that says they are part of the answer.

**D-F13-23 — A run's review is drawn as the command prints it.** From `GET /fire/v1/runs/{run_id}/review`,
which is the stored document `fire plan --json` printed: the outcome in the server's words; what was asked;
the class the plan was made for; the brain, how often it was called and whether anything left the machine;
per slot the choice (D-F13-22) with who made it, why, and how it was reached, what the ranking says about
itself, the choices that were refused and the questions nobody answered, then the other candidates in rank
order and the candidates kept out, each list closed until opened; the downloads with size, licence, hosts,
whether the file is large enough to ask for consent, and where it would be kept; the steps, or that none is
listed; the review's notes; the totals.

- **An intent nothing meets is an answer.** A slot with no choice is drawn from `undecided`: that nothing was
  chosen, the cause, how many candidates were judged, and for each reason how many it kept out with the
  review's example; then the nearest intent the review names, the command that plans for it, and one button
  that asks the judged catalogue for that intent. The review's `explanation` sentences stand above. The page
  counts nothing itself.
- **A pick that was not adopted** is drawn from `refused_pick`: the model, the review's sentence, and every
  file of that model with why it was kept out, above the plan as it stayed.
- **A total nobody estimated says "not estimated".** Where the document leaves a total out or sends null, the
  page says so with no other change. Until every document does, the review's note `time_not_estimated` is what
  tells nought from unknown for the time and the restarts: where the review carries it, those two say "not
  estimated" and the note's sentence stands beside them.
- **Consent.** A download whose disk plan says it is at or above the size the knowledge base asks consent for
  says that Fire would ask before fetching it. Nothing is downloaded from the page.

**D-F13-24 — The catalogue judged for this machine is a question, and Fire's answer.** The slot (the slots the
catalogue's models serve, in the order it first names each), the intent and, optionally, one model are sent as
the query of `GET /fire/v1/catalog/models`; the answer is drawn with D-F13-22: the ranked candidates best
first, those kept out, and what the ranking says about itself. Until the user chooses, the intent is the open
run's. An answer with nothing ranked is drawn as an answer, with every candidate and its reasons below it. A
refusal — a model the release does not hold — is Fire's sentence with its code and reason. The page says which
machine is judged in the contract's own terms: the saved profile, or a quick look when none is saved, never a
measurement; the ranking itself does not say which (§6.2), so the page does not either. Asking makes no run.

**D-F13-25 — A run's events are drawn from their types, and they are what make the page read the runs
again.** The six kinds of event the contract defines are told from any other by the generated type — the list
of kinds is checked against it by the compiler, so a seventh kind is a failing type check — and each is drawn
as one sentence from its typed fields, with the run, the time and the journal line it stands for. An event the
page does not know is still shown as it was sent. The stream replays nothing (Q-F12-13), so the page says that
it tells what happens from the moment it connected, reads the runs again when an event names a run it has not
heard of, and, when a review is ready, reads them again and opens that run. After Fire has stopped answering
and answers again, everything is read anew (D-F13-19).

**D-F13-26 — A brain's minimum is said from its terms, by formatting only.** Each term is a fact of the machine
profile, a comparison and a value. The fact is named by the sentence the contract's own schema gives it: the
generator writes, beside the vocabulary, every fact of the machine profile by its path with that sentence. A
choice inside a path's brackets is named by the vocabulary where it is a word of one. A value has a unit only
where the path states it — a path that ends in `_bytes` counts bytes — and is otherwise the number it is; a
fact the contract does not describe is shown by its path. The view keeps no table of names, thresholds or
units of its own. Where a row has no terms, the server's sentence is shown as it is.

**D-F13-27 — The hardware class comes from its own resource.** Where `status.api_features` names
`machine_class`, the machine's part shows the class, its tier in the server's words, its tags, the best
device, the memory a model may use with the rule that gave it, the release and the version of the rules, the
warnings the rules raised, and **which profile it was worked out for**: the saved one with when it was read,
or a look at the machine made on the spot with its depth. The path of the saved profile is not drawn: where a
person keeps their files is no business of a page (§6.2).

**D-F13-28 — What was measured, drawn by the page.** The part "What was measured" reads the open run's
tuning and benchmark records and what the server is serving, each only where `status.api_features` names it.
The tuning chart is SVG drawn by the component — no chart library: one bar per configuration tried at its
generation figure, its spread (the `std` of the benchmark record the row names) as a whisker, the plan's own
figure as a dashed line, the configuration kept marked. A configuration that failed or was cut has **no
bar**: its word stands where the bar would. A table under the chart states the same figures for a reader
who does not see it. Label each trial with its one-based position and repeat the same number next to
the full settings in the table. Reserve space above the plot for the baseline label. Long settings,
spread values and extra trials must not collide with adjacent labels on a compact live desktop.
The benchmark's generation figure stands beside the estimate the plan showed, with the
estimate's evidence level and whether the machine met the benchmark's requirement. Its fixtures are made by
the stand-in path, not typed: `apps/web/testdata/measured/` holds what `fire-bench`'s benchmark test wrote
(real benchmarks of the stand-in engine through the real endpoint, and the real tuning loop over stand-in
starts) and what a real `fire serve` sent in `fire-cli`'s endpoint test.

**D-F13-29 — A variant's way back, and what a failed step may switch to, drawn apart** (F04 D-F04-137,
D-F04-138). In the review, the actions of phase `rollback` are not drawn among what a setup would carry out:
they stand under their own heading, "How this is undone", with the same facts each action has, and a sentence
that `fire undo` carries them out and the run never does. Each of `plan.alternates` is drawn under "If a step
fails": the recipe and the step, the variant it switches to, its actions as every action is drawn (numbered from
1, with the sentence that a switch numbers them after the list), and its digest; the plan's
`alternates_sha256` closes the part. A review with neither draws neither part. The types are the generated
ones; nothing is worked out by the page.

- **A-F13-20** (D-F13-29) A recorded review given a rollback action and an alternate draws the first under "How
  this is undone" and not among the actions, and the second under "If a step fails" with its variant, its
  action and its digest; the recorded review as it is draws neither part.

### Evidence

**D-F13-20 — Fixtures are recordings.** A document a test reads was recorded from a real `fire serve`,
through the real forwarder, against a scratch state root holding a knowledge base compiled from the
knowledge-base repository — never typed in, never trimmed. A set of fixtures is a folder
`apps/web/fixtures/<set>/` with each body **exactly as it was served** — but for the path of the saved machine
profile, which the recorder writes as a neutral one — a `recording.json` that lists for
each file its request, its status and its content type, and a `NOTE.md` that says which Fire commit and
channel, which knowledge-base commit and release, on what date and with which commands. The recorder is
`scripts/record-fixtures.mjs`; it never records the two routes that return a token. A test that cannot find
its fixture **fails**.

**D-F13-21 — "Done" means it ran.** A part of the view is not called done until the real pair has been run —
`fire serve` and the development server — and the real documents have come through. The unhappy states are
seen for real, each from the condition that causes it and not from a fixture alone: nothing synced, no run
yet, a run with no plan, the server not running, a refusal, and a build for another channel. The recordings
of those states are the evidence, with their notes.

## 5. Per operating system

The view is a web page and behaves the same wherever a current browser runs. The development forwarder and
the scripts run on Node 24 or later on Windows, Linux and macOS, on x86-64 and ARM64, and use only Node's
standard library.

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| The page | current Firefox, Chromium-based browsers and Safari's engine | the same | the same |
| The development server's address | `127.0.0.1` | `127.0.0.1` | `127.0.0.1` |
| Where the forwarder finds the admin token | `admin.token` in the folder `FIRE_STATE_DIR` names | the same | the same |
| The token file's protection | F01's and F12's: the folder's access list | mode `0600` | mode `0600` |

**Not on a platform, on purpose:** nothing. **Not on any platform in M2:** finding the state root without
`FIRE_STATE_DIR` (Q-F13-8), and the IPv6 loopback address, which the server does not bind either (Q-F12-5).

## 6. What the other specs deliver, and what is still asked of them

### 6.1 Delivered

| Was waiting | Now | Drawn by |
|---|---|---|
| The review of a run | `GET /fire/v1/runs/{run_id}/review`, typed by F09's `Review`, the stored bytes | D-F13-23 |
| The catalogue judged for this machine | `GET /fire/v1/catalog/models?slot=&intent=&model=`, F06's `Ranking` | D-F13-24 |
| The events of a run | six typed events on `GET /fire/v1/events` | D-F13-25 |
| The hardware class | `GET /fire/v1/machine/class` | D-F13-27 |
| A brain's minimum in words | `minimum_terms` on each row of `GET /fire/v1/brain` | D-F13-26 |
| The resource and the command agreeing on a build for another channel | `GET /fire/v1/kb` says what `fire kb status` says | D-F13-18 |

### 6.2 Still asked

Each of these was seen in a real document. The view works around none of them silently: where it has a
reading, the reading is stated here.

| Asked | Of | Why | What the view does meanwhile |
|---|---|---|---|
| **Say which profile a ranking judged** — the saved one or a quick look, and its hash | F12, F06 | `Ranking` does not say; only the class does. A person cannot tell whether a ranking and a review rest on the same measurements | says how Fire chooses a profile, in the contract's terms, and not which one this ranking used |
| **Do not send the path of the saved profile** | F12, F03 | `/machine/class` carries `profile.file.path`, an absolute path that on a real machine holds the person's name. A page has no use for it | does not draw it; the recordings were made on a state root inside the source tree so that no fixture holds a person's path |
| **A unit on each term of a minimum** | F12, F07 | the unit of a value is only in the fact's name (`_bytes`) | formats bytes where the path says bytes, and nothing else |
| **Totals nobody estimated: absent or null, not nought** | F09 | `minutes: [0, 0]` and `reboots: 0` stand for "not estimated" in a plan and in a review | the review's note `time_not_estimated` decides; absent or null already says "not estimated" |
| **Keep the note's code until then, or make note codes a vocabulary** | F09 | a review's `notes[].code` is free text, and the view has to know one of them | knows exactly `time_not_estimated` |
| **A sentence for each code that has none** | F09 | `undecided.cause`, `refused[].violation`, `refused_pick.violation` and a class's warning codes are words for a program | shows the code as it is, beside whatever sentence the document does carry |
| **A reference to `#` inside the OpenAPI document** | F12 | `Predicate` refers to itself as `#`, which inside the document is the whole document | the generator reads `#` as the schema it stands in, and says so (D-F13-3) |
| **The attribute that describes `SlotReview.tied`** can go | F12 | the generator reads an array described place by place (`prefixItems`) now, as well as the counted form it reads today | — |
| **A plan's estimate is an open map** | F06, F12 | `plan.json` keeps metric names the contract does not type (D-F13-7) | matters only for a run that has no review |

### 6.3 The forwarder and F12's §6.3

F12 says "the forwarder adds nothing" and that the page presents the token; nothing in M2 can hand a page a
token. Q-F13-1 stands.

## 7. Acceptance criteria

Every criterion is a test, or a recording with its note. "The real pair" means the built `fire` serving a
scratch state root and this application's development server in front of it.

- **A-F13-1** `pnpm --filter ever-fire-web typecheck`, `test` and `build` pass on a clean checkout.
- **A-F13-2** (D-F13-2) The built page loads one script and one stylesheet from its own origin; `solid-js` is
  the only entry under `dependencies`.
- **A-F13-3** (D-F13-3) Generating the types and the vocabulary again gives the files on disk, byte for byte.
  A schema with a keyword the generator does not know makes it stop with the schema's name.
- **A-F13-4** (D-F13-20) Every recorded `2xx` body validates against the schema the OpenAPI document gives
  for its route, and every recorded refusal against the error document's schema. A missing fixture fails the
  test that names it. No fixture holds a token of any kind.
- **A-F13-5** (D-F13-5, D-F13-17) Each part, given its recorded document, draws the values of that document;
  given a recorded refusal, draws the server's sentence, code and reason; given "unreachable", says so.
- **A-F13-6** (D-F13-6, D-F13-7) A recorded plan is drawn with its slots, steps, totals and approval; the
  evidence level stands before the figures; a metric name outside F06's two is drawn as written and said to
  be undescribed; the page says what the outline does not hold. *Waits on a real plan.*
- **A-F13-7** (D-F13-9) The recorded bytes of a real stream, cut into chunks at every possible place, give
  the same events; the first is `hello` with the server's values; a comment is not an event; a frame without
  `hello` first is an error; a refusal stops the reader and a failure makes it wait.
- **A-F13-8** (D-F13-10, D-F13-11) Against a stand-in upstream that records what it receives: every forwarded
  request carries the upstream's own `Host`, no `Origin`, no cookie, and a session token — never the admin
  token; the admin token is sent only to the launch-token route; a `401` opens one new session and repeats
  once. A request with another `Host`, a foreign `Origin`, `Sec-Fetch-Site: cross-site`, or a method other
  than `GET` is refused by the forwarder and **nothing is sent upstream**. With no upstream listening the
  answer is the forwarder's own document. No response of the forwarder carries `Access-Control-*`. No message
  of the forwarder holds a token.
- **A-F13-9** (D-F13-4, D-F13-12, D-F13-15, D-F13-16) The sources under `src/`, the generated files aside,
  hold: no knowledge-base identifier; no `Authorization`; no browser storage; no `EventSource`; no markup set
  from a string; no call that prints a value back as JSON; a route named only where a part asks for its
  document; and, in the setup sections, no sentence outside the words modules.
- **A-F13-10** (D-F13-13) The sources name no absolute address of another host, and the built `index.html`
  carries the content-security policy.
- **A-F13-11** (D-F13-14) Every text and background pair the stylesheet uses has a contrast of at least
  4.5 to 1 in both themes; the stylesheet has a visible focus style, a reduced-motion rule and no fixed width
  wider than 320 pixels.
- **A-F13-12** (D-F13-11) The built assets do not contain the forwarder or the name of the token file.
- **A-F13-13** (D-F13-21) With the real pair: the page's documents arrive for a synced root; and each of
  nothing synced, no run, a plan that decides no slot, the server stopped, a foreign `Host` and a foreign
  `Origin` at the forwarder, a page on another port reaching Fire directly, a credential in an address, and a
  build for the `beta` channel has been produced for real and recorded, with the commit and release in its
  note. In a real browser: the page loads every part from its own origin, reads at 320 pixels without
  scrolling sideways, says that Fire is not answering when Fire is stopped, and reads everything again by
  itself when Fire is started again.

- **A-F13-14** (D-F13-22) The same candidate, drawn from a recorded review and from the recorded ranking for the
  same intent, reads the same, word for word; and the two documents agree to the last digit, both having been
  made from the saved profile. No summary line of a candidate holds a speed. In a drawn estimate the evidence
  and the basis come before the figure in the page; a prior that is a proposal says, in the server's words,
  that no measurement stands behind it, and how many measured rows it has.
- **A-F13-15** (D-F13-23) From the recorded reviews of the five intents on one machine: each of the three that
  planned shows its file, quantisation, size, context of native, memory planned of usable with what is to
  spare, the notes beside the candidate, the other candidates in the document's order, every candidate kept
  out with every reason, the download with size, licence, host and that it asks for consent, that no step is
  listed with the note that says why, and "not estimated" for the time and the restarts. Each of the two that
  planned nothing shows the explanation, the count per reason as the review gives it, the nearest intent, and
  a button that asks for exactly that intent. A recorded pick that was refused shows the model, the reason and
  the plan as it stayed. Totals that are absent or null say "not estimated" with no note.
- **A-F13-16** (D-F13-24) From the recorded rankings: for each intent the ranked candidates in the document's
  order and those kept out; for the two intents nothing meets, that nothing ranks, as an answer; for one model,
  only that model; for a model the release does not hold, the server's refusal; before a profile is saved,
  that nothing ranks and the estimator's reason. Changing the intent, the model or the slot asks again. A word
  the contract does not have is never sent: no address is made.
- **A-F13-17** (D-F13-25) From the recorded stream of a plan made in another process: every event is drawn as
  a sentence from its type, in order; the page reads the runs again for the new run and for its review, and
  reads nothing else again. With the real pair, in a real browser: a `fire plan` in another terminal appears
  as it happens and its review opens without a reload.
- **A-F13-18** (D-F13-26, D-F13-27) A recorded brain list is drawn with every term named by the contract's
  sentence for its fact, bytes as a size and a count as a count; a fact the contract does not describe is
  shown by its path. The recorded class is drawn with its release, its rules' version and the profile it was
  worked out for — saved, and a quick look — and the path of the saved profile is not on the page. No
  recording holds a path under a person's profile directory.
- **A-F13-19** (D-F13-17, D-F13-19) After a new reading, every part draws the new document: a state root that
  had no run and then has eight shows the eight, and marks the newest.

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F13-1** | F12 §6.3 says the forwarder adds nothing and the page presents the token; nothing in M2 can hand a page a token (Q-F12-3). | The forwarder opens a session and presents it; the page holds nothing (D-F13-11). F12's sentence and this one are to be reconciled when F15's `fire open` exists. |
| **Q-F13-2** | The hardware class was in no resource. | Answered by F12: a resource of its own, `GET /fire/v1/machine/class` (D-F13-27). Where a server does not name it, the view still draws `summary` when the machine document carries one. |
| **Q-F13-3** | A plan's estimate is an open map in the contract (§6.2). | The two names F06's spec fixes are labelled; anything else is shown as written. The lasting answer is a typed estimate in the document the server serves — the review has one. |
| **Q-F13-4** | Until the review is served, should the view show the catalogue's row for the plan's file, to give the quantisation and the size? | No (D-F13-4). The plan and the catalogue can be of different releases, and the join is the review's work. |
| **Q-F13-5** | What will `api_features` call the catalogue judged for this machine? | Answered by F12: `catalog_models`, and `machine_class` for the class. The view asks for both by name. |
| **Q-F13-11** | Should the page draw how a candidate's score is made up (`utility`, its terms and weights, `intent_distance`)? | Not in M2. The command does not print them either, and a weight without its words would be a number dressed as an explanation. The review carries them for when the words exist. |
| **Q-F13-12** | When a review is ready the page opens that run, even if the reader had opened another. | Yes in M2: the run that was just made is what the reader is waiting for. Revisited when a run can be started from the page. |
| **Q-F13-6** | On a build that trusts no key for its channel, the server says "run `fire kb sync`", which that build refuses (Q-F12-11). Should the view warn? | No: it would be the view deciding what a channel can do. It shows the channel and the server's sentence side by side (D-F13-18). F03 and F12 have since given the command and the resource the same, right sentence, and the view shows it. |
| **Q-F13-7** | Which language? | English in M2. The text is in one module; localisation is M5. |
| **Q-F13-8** | The forwarder needs `FIRE_STATE_DIR`. A developer who uses the default state root has to name it. | Named, not found: working the default folder out in JavaScript would be a second copy of F01's layout. `fire state --json` prints it. |
| **Q-F13-9** | Should a licence's address be a link? | Text in M2. A link is a navigation to another host started from a page that promises to leak nothing; it deserves its own decision, with the referrer policy and the wording, in M5. |
| **Q-F13-10** | The gate builds and tests Rust only. | What the gate needs for the view is in [plan.md](plan.md) §6. |
| **Q-F13-13** | Where does the person say what the model is for (F06 §13's workloads: `chat`, `coding`, `agent`)? | Not in M4: the view ranks for the release's default workload. M5 asks "what will you use it for?" beside the intent and passes the answer as the judged catalog's `workload` (F12 D-F12-52) and the run's constraint (F09 D-F09-82); the command line has `--workload` (F15 D-F15-31). **Answered in M5 by D-F13-38.** |

## 9. M5 — the setup view, complete

M5 ends when "a person completes setup in the browser". The milestone's exit demo says what that means: a person
who has not seen Fire chooses a brain, reads the machine card, picks an intent, replaces the recommended model
with another from the catalogue and sees the estimate change, approves a plan that holds a step needing an
administrator, watches the benchmark and tuning charts, copies a working test command from the endpoint card,
and — after the hardware changes — is offered a new plan; everything usable at 1470 × 695. M2 to M4 built a
page that reads; this section is the page that also asks Fire to act, over the routes F12 §9 adds, and keeps
the rule of §1 while it does: **the view holds no decision and no knowledge.** Every button sends a person's
choice, and which buttons exist is the server's answer (D-F13-33). The requests it makes are F12 §9.6's,
shared with that spec.

### 9.1 What M5 adds, and what M2's rules become

| M2 rule | In M5 |
|---|---|
| D-F13-1: one page, no router, no store | stands. The steps of D-F13-34 are sections of one page; which is open follows the server's documents, not an address |
| D-F13-2: one run-time dependency | stands: `solid-js` and nothing else reaches the browser. The considered list gains one row (D-F13-49) |
| D-F13-4: no decision, no knowledge | stands, and is extended to writing (D-F13-33) |
| D-F13-10: the development forwarder | stays, for development only, and forwards writes (D-F13-31) |
| D-F13-11: the browser holds no credential | **replaced** by D-F13-32: the page holds its own session, in memory |
| D-F13-12: no token in the browser's code | **amended** by D-F13-32: one module sets `Authorization`; still no storage, no `EventSource`, no token in an address |
| D-F13-13: no remote resource; addresses drawn as text | stands for requests; an address the person must open is now a link (D-F13-37) |
| D-F13-15: words in their own modules | becomes message catalogues for more than one language (D-F13-50) |
| D-F13-19: read when opened and when asked | stands, and the `setup` and `operation` events read what changed (D-F13-34) |
| D-F13-20: fixtures are recordings | stands, for writing too; one field is replaced at recording (D-F13-52) |

**Not in M5, on purpose:**

| Not built | Why | Comes with |
|---|---|---|
| The stats-sharing switch and its payload preview | nothing is shared before F18 exists; the welcome says this build shares nothing (D-F13-48) | M7 (F18, F14) |
| A provider's API key typed into the page | F12 Q-F12-15; the brain card names the command that stores it (D-F13-37) | not decided |
| Choosing the slots a run sets up | F11 serves text in M5, and a run takes no choice of slots until the command line does (`--slots`, M6, F09 §16 and `AR-F15-M6-3`; F12 D-F12-63). The slot toggles are drawn from the catalogue when the generated `RunRequest` has `slots`, and send what is ticked; until then the page names the slot the release plans and sends none | M6 |
| The dashboard's pages, the desktop shell | F14, F16 | M7 |
| A browser driven by the tests | D-F13-54 and Q-F13-15 | M7 at the earliest |

### 9.2 The page and its session

**D-F13-31 — The page is served by Fire; the forwarder is development tooling, and forwards writes.** The built
page is compiled into `fire` and served at its own origin (F12 D-F12-53); `scripts/embed.ts` copies the build
there, and the view's gate checks the copy (F12 A-F12-31). The development forwarder of D-F13-10 stays for a
page under development and gains what writing needs, with its checks made first:

| Check | Refused with |
|---|---|
| the method is `GET`, or `POST` to a route the generated table marks as writing | `405`, `METHOD_NOT_ALLOWED` |
| a `POST` carries an `Origin`, and it is the development server's own | `403`, `ORIGIN_NOT_ALLOWED` |
| a `POST`'s declared body is at most 16 KiB | `413`, `BODY_TOO_LARGE` |
| neither token route is asked for by the page | `403`, `ROUTE_NOT_FORWARDED` |

Upstream it sends what it sent before, plus, for a `POST`, the body as it came, `Content-Type` and
`Idempotency-Key`. In development the page has no session of its own (it was not opened with a launch
address), so it sends no `Authorization` and the forwarder adds its own session, as in M2; a page served by
Fire presents its own. The forwarder is still not part of the build (A-F13-12).

The build puts every file but `index.html` under `assets/`, because the server serves nothing else without a
token (F12 D-F12-53): the icon moves from `public/favicon.svg` to `public/assets/favicon.svg` and `index.html`
names it there. `build.assetsInlineLimit` is `0`, so no file becomes a `data:` address, which the page's
content-security policy refuses.

**D-F13-70 — The copy `fire` embeds, and its manifest.** `pnpm --filter
ever-fire-web embed` (`scripts/embed.ts`) copies `dist/` to `crates/fire-server/web/`, removing what an older build
left there, and writes `crates/fire-server/web/manifest.json`:
`{ "files": [{ "path", "media_type", "bytes", "sha256" }] }`, sorted by path, two-space JSON with a final line
feed. `path` is `index.html` or `assets/<name>`, where a name is one segment of `A-Z a-z 0-9 . _ -` that does not
start with a dot; `media_type` is one of four (`.html` `text/html; charset=utf-8`, `.js` `text/javascript;
charset=utf-8`, `.css` `text/css; charset=utf-8`, `.svg` `image/svg+xml`); `sha256` is lower-case hexadecimal.
Any other file, name or kind stops the copy, as `fire-server`'s build script stops on such a manifest (F12
D-F12-53). `crates/fire-server/web/.gitattributes` (`* -text`) keeps Git off the bytes. The view's
tests make a production build and compare it with the checked-in copy byte for byte (`embed.test.ts`, A-F12-31);
`embed --check` says the same from the command line. A test's build runs with `NODE_ENV=production`
(`src/test/build.ts`): under Vitest's `test` the bundle is another one, so the built-page checks of A-F13-9
read the bundle that ships.

**D-F13-32 — The page holds its own session, in memory, in one module** (replaces D-F13-11, amends D-F13-12).
`src/shared/api/session.ts` is the only module that reads the address's fragment and the only one that sets
`Authorization`:

1. Before the page renders anything, it reads `#launch=<token>` and at once removes the fragment from the
   address bar and the history entry (`history.replaceState`), whether or not the token is any good.
2. It presents the launch token at `POST /fire/v1/sessions` and keeps the session token in a variable of the
   module. Nothing else holds it: not the DOM, not the console, not storage of any kind, not an address.
3. Every request of the client carries it. A `401` ends the session: the page drops the token and shows the
   no-session state.
4. The no-session state — no fragment, a fragment that was spent or ran out, a reload, a session that ended —
   says that this page needs to be opened from Fire, and how: `fire open`, or `fire serve --open` when Fire is
   not running; it makes no request but the one that failed.

A-F13-9's test changes accordingly: `Authorization` may appear in `session.ts` and nowhere else under `src/`,
and the rest of D-F13-12 holds as written.

**D-F13-68 — The session, in order.** `main.tsx` calls
`takeFragment` before anything is drawn: any fragment is removed with `history.replaceState`, and only one of the
exact shape `#launch=<token>` is kept, in a variable of `session.ts`. `Page.tsx` presents it (`openSession`), and the
setup view reads `status` first and everything else — the other documents and the stream — only once `status` has
answered, so a page Fire does not take makes the one request that failed. A page opened without a fragment sends its
first request without a session: through the development forwarder it reads as in M2, and from Fire it gets `401`.
The session ends — and from then on `get`, `post` and the stream send nothing and return "not sent" — when the
launch token is refused or cannot be presented, or at Fire's first `401`; the no-session state says which
(`none`: a page that never had one; `refused`; `unreachable`; `lost`: a session Fire stopped taking). The client
returns "not sent" too for a command whose parameters, idempotency key or body the route's declaration would
refuse, so nothing the server would refuse leaves the page. **D-F13-69 — The forwarder's order.** After `Host`,
`Origin` and `Sec-Fetch-Site` as in M2: a token route is refused first, whatever the method
(`ROUTE_NOT_FORWARDED`); then `GET` is forwarded; a `POST` must be to a writing route of the table, path only, each
parameter matching its pattern (else `METHOD_NOT_ALLOWED`), carry one `Origin`, its own (else
`ORIGIN_NOT_ALLOWED`), and state a length of at most 16 KiB with no `Transfer-Encoding` (else `BODY_TOO_LARGE`).
Upstream it sends Fire's `Host`, its session, `Accept`, and for a command the body as it came with
`Content-Type`, `Idempotency-Key` and the length it counted — nothing else of the browser's.

### 9.3 Writing without deciding

**D-F13-33 — The page asks Fire to act; it decides nothing about what Fire does.** Three rules, each with a test:

- *What can be sent is closed.* A writing request is made only from the generated route table, by
  `post(route, parameters, body)`, whose body type is the route's generated request type. Every value in a body
  is either the person's own input — a word they chose from a vocabulary the server gave, a model they picked
  from the catalogue, a name they typed for a key — or a value a document the server sent carries, copied as it
  is (a run's id, a plan's `actions_sha256`, the intent and workload of the run being planned again). The page
  computes no value it sends.
- *Which buttons exist is the server's answer.* For the setup run, the page draws a command only when
  `status.setup.offers` names it (F12 D-F12-65); for the run's next step, only what `waiting` says it waits for.
  A command that is not offered is not drawn disabled with a reason the page made up: it is not drawn.
- *What happened is read, not assumed.* After a command is accepted the page shows that it was sent and waits
  for the server's documents and events to say what came of it; it never draws a state it expects. An answer
  `202` is "asked", not "done".

**D-F13-34 — The setup is a sequence of steps, and the server's documents say which one the person is at.**
The page shows ten steps as a timeline on the left (stacked above at narrow widths) and the open step's cards
as the canvas:

| Step | Its cards |
|---|---|
| 1 Welcome | D-F13-35 |
| 2 Knowledge base | the knowledge-base card, sync |
| 3 Brain | D-F13-37 |
| 4 Machine | D-F13-36 |
| 5 What for | D-F13-38 |
| 6 Review | D-F13-39, D-F13-40, D-F13-47 |
| 7 Setting up | D-F13-41; for a failed run, the undo card of D-F13-44 |
| 8 Measured | D-F13-42 |
| 9 Ready | D-F13-43, and the undo card of D-F13-44 |
| 10 Plan again | D-F13-45 |

Which step is open is worked out by one table over the server's own words, never from what the page
remembers. The rows are tried in this order and the first that holds opens its step — what is in hand first,
then where the setup run stands, then what is still missing:

| Order | Opens | When |
|---|---|---|
| 1 | 2 Knowledge base | a `kb_sync` operation is in hand |
| 2 | 4 Machine | a `profile_save` operation is in hand |
| 3 | 3 Brain | a `sign_in` operation is in hand, or `setup.waiting` is `brain` (the setup run is `PAUSED_BRAIN`) |
| 4 | 9 Ready (its undo card) | an `undo` operation is in hand |
| 5 | 6 Review | the setup run is in `REVIEW` (`waiting` is `approval` or `question`) |
| 6 | 8 Measured | the setup run is in `BENCH`, `TUNE`, `VERIFY` or `PUBLISH` (the run's order, F09: `EXECUTE`, `BENCH`, `TUNE`, `VERIFY`, `PUBLISH`, `DONE`), so the charts are watched while they are made; the run's states stay in the timeline beside them |
| 7 | 7 Setting up | the setup run is in `EXECUTE`, `WAITING_APPROVAL`, `WAITING_REBOOT`, `ROLLING_BACK`, `FAILED` or `CANCELLED` |
| 8 | 10 Plan again | `setup.rerun` is present |
| 9 | 9 Ready | the setup run is `DONE` |
| 10 | 1 Welcome | `status.state` is `new`, the root holds no setup run and `kb` is `kb_not_synced` |
| 11 | 2 Knowledge base | `kb` is `kb_not_synced` |
| 12 | 3 Brain | no brain is selected (`brain.selected` absent) |
| 13 | 4 Machine | no profile is saved (`machine/class` says it was worked out from a probe just made, not read from the saved file) |
| 14 | 5 What for | otherwise |

`offers` holding `plan` opens no step: `plan` is offered beside a run in `REVIEW`, `FAILED` or `DONE` alike (F12
D-F12-65), and it is drawn as "Plan" on step 5 and as "Plan again" on steps 6 and 10. Every step before the open
one in the timeline shows as done with what it holds, and the person may open any step to read it. The table is
presentation — which panel to open for which of the server's words — and a test walks it over every recorded
status, including one of each row (A-F13-23). The page reads `status` again on every `setup` and `operation`
event (F12 D-F12-64) and after every command it sent; nothing is polled.

The timeline also carries the run's events as sentences (D-F13-25), each decision with the brain's `why`
drawn as text, and the question cards of D-F13-39 where the run asks one.

**D-F13-35 — The first run.** Step 1 says, in plain words, before anything is fetched: what Fire will do on
this machine (look at it, fetch its knowledge base, propose a plan, and change nothing until the person
approves); what leaves the machine and to whom — the knowledge base and the files a plan names come from the
hosts the knowledge base lists, a brain the person chooses may send what the page shows in D-F13-47, and
nothing else; that this build shares no results with anyone (D-F13-48); and that every change can be undone,
except what the plan marks as not undoable. One button, "Start", sends `POST /fire/v1/kb/sync` when the
knowledge base is not synced and then `POST /fire/v1/machine/profile` when no profile is saved, each followed
by its operation's events (F12 D-F12-62). The knowledge base comes before the brain question, by default,
because the brains and what they need are in it.

**D-F13-36 — The machine card, measured, with its evidence.** The machine part of M2 (D-F13-5, D-F13-27) is
the machine card: the class, the devices, memory, storage, the probe's warnings, and which profile the class
was worked out for. While no profile is saved the card says that what it shows is a quick look and that a plan
will measure first; "Measure this machine" sends `POST /fire/v1/machine/profile` and the card is read again when
the operation ends. A measurement is drawn with its unit and with what the probe says of how sure it is (its
confidence and note), never as a bare number. A warning is its code and the probe's sentence. Nothing on the
card is judged by the page: "enough memory for …" is never said here, because it is the estimator's to say, and
it says it on the candidates (D-F13-22).

**D-F13-60 — The machine card lets a person choose the device a plan is for** (M5; F09 D-F09-110, F12
D-F12-80). Where the machine has more than one device a model can run on, the machine card lists them — each
card by its name and memory, and the processor — with the one the knowledge base's rules choose marked as such
(`GET /fire/v1/machine/class`'s `best_device_id`), and lets the person pick another. The pick is sent as
`device` with the plan request (`RunRequest.device`) and with the judged catalog's query, so the candidates the
page shows are ranked for that device; the page judges nothing about it: a device the server refuses is shown
with the server's sentence (`DEVICE_REFUSED`), and a plan that cannot be made there is the review's own answer.
A run that is carried on keeps the device it was planned on, and the card says which. *Built with* F12's
routes; the command line has it too (`fire plan --device`, F15 D-F15-41).

**D-F13-37 — The brain card.** The brains of `GET /fire/v1/brain` (D-F13-5, D-F13-26) are a list the person
chooses from, in the server's order; the one the settings name is marked. A brain the server judged this
machine to be below the minimum of (`meets_minimum: false`) is shown with its terms (D-F13-26) and without a
button to choose it. Choosing sends `POST /fire/v1/brain/selection`. A run that waits for its brain
(`waiting: brain`, the run's `PAUSED_BRAIN`) is shown here with the run's own reason, the commands `offers`
holds — carry on, or choose another brain and carry on — and nothing chosen for the person. A brain that needs
something the page cannot give is shown with what it needs and how to give it:

- a sign-in to Ever: "Sign in" sends `POST /fire/v1/auth/device`; the operation's `progress` gives a code and an
  address, which the page shows as the code in large type and the address as a link the person opens in their
  browser — the only link to another host the page draws besides a licence's (below). The page shows the
  operation's end; it never sees a token. Where the build cannot sign in, the operation fails with its code and
  sentence, and the page shows them;
- a key of the person's own: the command that stores it (`fire brain set byok`), with the sentence that the page
  does not take keys in this version (F12 Q-F12-15).

*Links* (answers Q-F13-9). An address that a document carries and that the person has to open — the sign-in
address, a licence's text — is drawn as a link whose visible text is the whole address, with `rel="noopener
noreferrer"` and `referrerpolicy="no-referrer"`, opening in a new tab. Every other address stays text. The page
itself still requests nothing from another host (D-F13-13).

**D-F13-38 — What it is for: the intent, the workload, the slots and the model** (answers Q-F13-13). Step 5 is
the question a plan answers, asked in the person's words, with Fire's ranking as the live answer beside it
(D-F13-24):

- *The intent* — the five stops of the generated vocabulary, in the server's order, each with its sentence, as
  a group of radio buttons.
- *What will you use it for?* — the release's workloads from `GET /fire/v1/workloads`, in the release's order,
  the one it marks `default` chosen until the person chooses another. Each is drawn by the release's own
  `title` and `summary` (`KR-63`); a release that gives a workload none is drawn by its id, with the sentence
  that the knowledge base gives no description for it. Beside each, what the release states it needs — the
  context it asks for, how many requests at once, whether tool calling is needed — formatted from the
  document's fields with their units (D-F13-16). Where `workloads` is not a feature of the server the question
  is drawn disabled with the sentence that this Fire ranks for its default.
- *The slots* — from the catalogue, in its order (as D-F13-24), as toggles only when the generated `RunRequest`
  has `slots` (M6, F12 D-F12-63); none ticked sends none, and the release's own default applies. In M5 the
  page names the slot the ranking is for and sends no slots.
- *A model of the person's own choosing* (optional) — any model of the catalogue, with the judged catalogue's
  record of it in that model's row (D-F13-24). Choosing one asks the judged catalogue for it, so the person sees
  its estimate change before anything is planned.

Each change asks the judged catalogue again with the intent, the workload, the slot and the model, and draws
the answer with the one candidate component (D-F13-22). "Plan" sends `POST /fire/v1/runs` with a new
`Idempotency-Key` made when the button is pressed (and the same one if the request has to be sent again after
the network failed), the intent, the workload and the model as chosen (and the slots, once the request takes
them), and `max_class` only when the
person is planning again at a grant (D-F13-39). In `REVIEW`, replacing the chosen model is a pick (`POST
…/picks`, D-F09-18): the review is written again and read again when `review_ready` arrives; a pick that was not
adopted is drawn from `refused_pick` as D-F13-23 says, with the model's own reasons — the person sees why, and
the plan as it stayed. Changing the intent or the workload in `REVIEW` plans a new run; the old one is left
unapproved, which changes nothing (D-F09-60).

**D-F13-39 — The review, with every step that needs an administrator and why.** The review of D-F13-23 is the
plan card, with what M4 added drawn as follows (`AR-F13-1`, F09 D-F09-79):

- *A return to review at the estimate checkpoint* (F09 D-F09-162) — the current run's
  `reestimate` note with `within: false` gives the reason above the previous plan. Refresh
  the journal when the server puts down the run even if it never left `REVIEW`. Move the
  existing **Plan again** action here when offered. Never submit it automatically.
- *Each action* — its number, its step, its kind, its class as a word with the server's sentence, the consent
  flags it needs, what it downloads with size, licence and host, and how it is undone in the server's words. An
  action that cannot be undone is marked with the words "cannot be undone" before its class, never by colour
  alone, and is counted in the approval (D-F13-40).
- *A step of class S3* — that it changes the machine for every user, that the system will ask for an
  administrator for it, and why it needs one: `elevated_because` exactly as the review states it. That one
  sentence already holds both halves (F09 D-F09-79, F04 D-F04-140, in `fire-agent`): why no variant without an
  administrator fits, then the recipe's own `why_elevated` reason or the server's words that the recipe does not
  say. The page adds nothing to it and never writes "the recipe does not say" itself.
- *A step of class S4* — what it disrupts: that the computer has to restart, and what carries the setup on
  after it (D-F13-41).
- *`with_grant`* — where a grant above the plan's would select another variant: which class, which variant,
  and one button, "Plan again with this permission", which sends a new `POST /fire/v1/runs` (with a new
  `Idempotency-Key`) with the same intent, workload and model and that `max_class`. The page never widens a
  grant on an existing plan: a plan is made at its grant (F09 D-F09-75), so a wider grant is a new plan the
  person reviews again.
- *The way back and the alternates* — the parts "How this is undone" and "If a step fails" stand as D-F13-29
  draws them.
- *Totals* — downloads, the actions that need an administrator, the restarts, the time; a total nobody estimated
  says "not estimated" (D-F13-23).
- *Questions* — a question card the run raised (D-F09-20) is drawn from the run's own documents: the prepared
  question's words, or the brain's text drawn as text and labelled as the brain's; its options as buttons;
  answering sends `POST …/answers` with the question's and the option's ids (`AR-F09-24`). The page never sends
  text for an answer.

**D-F13-40 — Consent, grants and the approval.** The approval is one form under the review, with nothing
pre-ticked:

1. *The grant*, as a sentence: the class the plan was made at (`Review.grant`, `AR-F09-26`), with the sentence
   of the generated vocabulary for that class — in plain words, S2 is "changes for you only", S3 adds "changes
   that need an administrator, each asked for by the system", S4 adds "restarting the computer". Until the
   review states its grant, the page says that this review does not state it, and each action still shows its
   own class. The person does not set the grant here (D-F13-39).
2. *Each consent the plan needs* — one checkbox per flag of `Review.consents` (`AR-F09-26`), labelled by the
   flag's sentence from the vocabulary and listing the actions that need it (a licence with its name and link,
   a large download with its size). Until the review carries `consents`, the page lists the flags of the
   review's actions one checkbox per distinct flag, and says that it collected them from the action list —
   the one count the page makes, stated where it is made.
3. *A restart* — where the plan holds one: "I will restart the computer myself" (`reboot: later`, chosen) or,
   only when the grant is S4, "Fire may restart the computer when it needs to" (`now`).
4. *Approve* — enabled when every consent is ticked; it opens a confirmation (a native `<dialog>`) that says
   what will happen in counts the review states: what is downloaded and its size, how many system prompts, how
   many restarts, how many actions cannot be undone. "Approve and set up" sends `POST …/approval` with the
   plan's `actions_sha256` as `GET …/plan` gave it, the ticked flags and the restart choice — nothing else.

A refusal — `ACTIONS_CHANGED` (the list is no longer the one shown; the page reads the review again and says
so), `CONSENT_MISSING`, `CLASS_NOT_ALLOWED`, `ALREADY_APPROVED` — is drawn as D-F13-46 says, and nothing is
assumed approved.

**D-F13-41 — Setting up: progress, the administrator's prompt, a restart, carrying on, cancelling.** Step 7
draws the run as it is carried, from its events (D-F13-25) and its documents:

- *Progress.* The states from `EXECUTE` to `PUBLISH` as an ordered list with the current one marked in words;
  under it every action of the list with its state (waiting, started, finished, failed with its code). A
  download shows a `<progress>` element and "1.20 GiB of 4.70 GiB" from the `progress` event; the page does not
  work out a speed or a time left. A screen reader is told of each state entered and each action that ends —
  not of every byte (D-F13-49).
- *The administrator's prompt.* On `elevation_requested` the page says, once and as an alert, that Fire is
  asking the system for an administrator for that action, and where the prompt is: a dialog of the system
  (`prompt: system`) or the terminal Fire was started from (`terminal`). It never asks for a password. A
  prompt that was declined ends the action `ELEVATION_DECLINED`: the page says that nothing of that action was
  done and offers what `offers` holds — carry on (be asked again) or undo.
- *A restart.* In `WAITING_REBOOT` the page says that the computer has to restart before the setup can go on;
  whether Fire will carry on by itself after the restart (`waiting_reboot.hook` set) or the person has to open
  Fire and press "Carry on" (`hook: none`); and that this page will close with the browser. "Restart now" is
  drawn only when `offers` holds `restart` — the approval granted S4 — behind a confirmation; it sends `POST
  …/restart`. A "Carry on" on the same boot is answered that the run still waits, and the page says so.
- *Carrying on.* An interrupted or failed run that `offers` lets resume has "Carry on" (`POST …/resume`); a run
  another process carries (`setup.writer` is `other`) is drawn from its events with the sentence that another
  Fire command is carrying it, and no command is drawn.
- *Cancelling.* While the run is carried, "Cancel" (behind a confirmation that says what stays: what is
  finished stays until undone) sends `POST …/cancel`.

**D-F13-42 — What was measured: the benchmark, the calibration and the tuning** (extends D-F13-28). Step 8
draws, for the setup run: the tuning chart and its table (D-F13-28); the benchmark's records with each figure's
unit and depth, beside the plan's estimate for the slot as the record states it, with the estimate's evidence
level first and whether the machine met the benchmark's requirement — two figures side by side, and no ratio,
difference or "faster than expected" worked out by the page; and the calibration from `GET
/fire/v1/machine/calibration`: per engine, backend and device, what was calibrated, from which record, and when,
in the document's words. The estimates of D-F13-22 already say when they rest on a calibration (`calibrated`),
so a person who plans again sees the evidence level change.

**D-F13-43 — Ready: the endpoint card.** Step 9 is the card the exit demo ends at, from `status.endpoint`: the
base address, each model served with whether it is serving (and the reason when it is not), and the ready-made
commands of `endpoint.examples` (F12 D-F12-67). "Make a key" asks for a name (prefilled with a sentence of the
words module, changeable) and sends `POST /fire/v1/keys` with an `Idempotency-Key`; the key's text is shown once,
with a button to copy it and the sentence that it will not be shown again, and is put in place of `<key>` in the
commands, which the person copies with one button each (`navigator.clipboard`). The key's text is held in the
card's memory until the page is left and is never written anywhere else. Without a key made here, the commands
keep `<key>` and the card says where keys are listed (`GET /fire/v1/keys`, drawn below by name and date only).

**D-F13-44 — Undo.** Every run `GET /fire/v1/undo` lists is drawn with how much it holds open and kept, newest
first; "Undo" is drawn on exactly the runs whose `may_undo` is true (F12 D-F12-63) — the order in which runs
may be undone is F04's (D-F04-25) and the server's to apply, never the page's. The confirmation says what will
be removed and what is kept: the model files stay unless the person ticks "also remove the downloaded models"
(`models: true`), beside the size the list states for them (`kept_bytes`). The `undo` operation's result is drawn as `fire undo` prints it (D-F15-20):
what was undone, what was kept and in which files, what could not be undone and why. A failed run offers undo
beside "Carry on" (F04 Q-F04-3: an attended run asks), and the page does not choose between them.

**D-F13-45 — Planning again when the machine changed.** When `setup.rerun` is present (F12 D-F12-66), step 10
says that the hardware or a driver of this computer has changed since it was set up, and offers "Plan again
for this machine" where `offers` holds `plan`, which sends `POST /fire/v1/runs`, with a new `Idempotency-Key`,
carrying the intent and workload of the run that published the configuration, copied from its `run.json`
(`intent`, and `constraints.workload`, F09 D-F09-81); the server measures the machine again before it plans (F12
D-F12-66), and the review that comes back is reviewed like any. The page does not say what changed beyond the server's words: the two hashes are
fingerprints, and the machine card shows the machine as it is now.

**D-F13-46 — Errors, with their codes.** Every refusal is drawn as D-F13-17 says — Fire's sentence, its `code`,
its `reason` — and now also its `exit_code`, so a person who reads the page and a person who reads the command
line can tell they met the same thing. A run's failure is the failed action's `ActionCode` with the sentence the
generated vocabulary gives it, the action it happened in, and the commands `offers` holds next. A refusal of the
`conflict` class names what holds the operation (`holder`) and reads it again; `state_locked` names the other
process's id and says that another Fire command is changing this machine. A forwarder's own refusal is still
said to be the forwarder's (D-F13-10). The page never retries a command by itself, except a run's `POST` with
its same idempotency key after the request did not complete.

**D-F13-47 — What is sent to the brain.** Under the review, a closed section "What was sent to the brain" lists
each brain call of the run from the journal's brain lines (`GET …/journal`, D-F13-5): the brain, the stage and
slot, and F07's record of what was sent — each block with its token count and whether it left the machine — as
text, never as markup (F07 D-F07-7). A brain with no model shows that nothing was sent. The run's events carry
none of this (D-F12-28); the section is read only when opened.

**D-F13-48 — Sharing is not in M5.** The welcome and the ready card say that this build shares no results;
the switch and its preview arrive with F18 and are drawn when `status.api_features` names `sharing`. Drawing a
switch that sends nothing would be a promise the build does not keep (F12 §9.1). *Superseded, for a Fire that serves sharing, by D-F13-97.*

**D-F13-67 — The table reads a `Situation`, and "in hand" means running.**
`src/setup/steps.ts` is the table as data (`ROWS`, tried in order) over a `Situation`: `Status.state`,
`Status.operation`, `Status.setup`, the state of the run `setup.run_id` names (from that run's record), and three
facts other documents state — whether the knowledge base answered `kb_not_synced` (only that refusal counts as not
synced: a Fire that does not answer is not "not synced"), whether `BrainList.selected` is present, and whether the
hardware class was worked out from the saved profile (`HardwareClass.profile` is `file`). `situation()` reads them
from the documents and from nothing else. An operation is *in hand* while its `state` is `running`; one that
ended is `Status.operation` too (F12 D-F12-62) and opens nothing. A run between planning states (`PLAN`,
`FILTER`, …) falls to row 14, the step the person pressed "Plan" on. Where each command of `offers` is drawn is
listed beside the table (`commandSteps`): `plan` on steps 5, 6 and 10; `pick`, `answer`, `approve` on 6; `cancel`
on 7 and on 8, because a run in `BENCH` or `TUNE` opens step 8 and is still being carried; `resume` on 3 (a run
waiting for its brain) and 7; `restart` on 7; `undo` on 7 and 9. A word `offers` holds that the page does not know
is drawn nowhere. Beside the recordings of D-F13-52, `steps.test.ts` walks situations written from F12
D-F12-62 and D-F12-65's shapes, one or more for every row.

**D-F13-71 — The canvas.** `SetupView.tsx` draws the
timeline (`Timeline.tsx`, a `nav` of ten buttons; the step the table opens has `aria-current="step"`, the one
shown `aria-pressed`, and each says in words whether it is done, where the setup is, or to come, with what a done
step holds — the release, the brain's kind, the class, the intent), the open step's cards in `main`, labelled by
the step's heading, and the run's events in an `aside`. "This Fire" (the status facts) is a closed part of the
footer. A step the person opens stays shown until the server's words open another; a "Back to where the setup
is" button returns. Until `status` is a document the canvas draws its outcome instead of a step. The page reads
the documents of the run `Status.setup.run_id` names and no other (the run list is not read); a command's
answer, whatever it is, reads everything again. Cards draw headings at the level of where they are drawn
(`Inside`, `Heading` in `sections/Section.tsx`), so a part reused in a step keeps the outline in order.

The machine card draws the probe's quick measurements (`MachineProfile.measurements`) as D-F13-36 says: each
kind as the contract's word, its figure with its unit — a byte count as a size — the device it was taken on, and
the probe's note, with when they were taken; a fast probe has none and the card draws none.

**D-F13-72 — "Start" is the view's.** The press is kept by the view, not by the welcome card, because the steps
change under it: the sync's operation opens step 2 and the measurement's opens step 4. When the sync's operation
ends well and no profile is saved, the view sends `POST /fire/v1/machine/profile` once; when it fails, the start
ends and step 2 shows why.

**D-F13-73 — Choosing a brain sends the contract's kind.** `BrainChoice.kind` is a word of `BrainKind`
(`local`, `ever`, `byok`, `none`); a row of `GET /fire/v1/brain` carries the knowledge base's own word for its kind
(`local`, `cloud`). A row whose word is a `BrainKind` word gets **Use this brain**, sending that kind and the row's
id; another row (a `cloud` brain) is drawn with the sentence that `fire brain set` chooses it, because which of
`ever` and `byok` it is would be knowledge the page does not hold. **Plan with no brain** (`kind: none`) is always
offered where `brain_select` is served, and **Sign in** wherever `sign_in` is, not tied to a row. *Asked of F07 and
F12:* the brain list's row should state the `BrainKind` a choice of it is, and what it needs (a sign-in, a key);
D-F13-80 replaces the fallback once the field exists.

**D-F13-74 — The fallbacks M5 ships, by name.** Each is drawn from the field where it exists, and named here:

| Waits on | What the page does until then |
|---|---|
| a vocabulary of `ActionCode` | a failed action's code is drawn as the code, without a sentence |

*No fallback is needed for:* `AR-F09-24` — the `Host` serves `POST …/answers`, and the page answers through it
(D-F13-78); `KR-63` — the knowledge base states each workload's `title` and `summary` and the page draws them (a
release that gives a workload none is drawn by its id with D-F13-38's sentence, which is the spec's behaviour and
not a fallback); the brain list's kind — F12 D-F12-86 gives each row its `choice` and `needs`, and D-F13-80 draws
them.

**D-F13-80 — A brain row is chosen as the server says it may be** (F12 D-F12-86; replaces D-F13-73's fallback).
Every row whose `choice` is present and whose `needs` is not `terminal` gets **Use this brain**, sending that kind
and the row's id — a `ever` row with the sentence that it needs a sign-in, which **Sign in** below starts; a row
that needs the terminal is drawn with its `command`, as code, and no button; a row with no `choice` with the
sentence that `fire brain set` chooses it. A row this machine is below the minimum of keeps D-F13-37's sentence and
no button. The page maps no word of the knowledge base to a kind.

`AR-F09-25` (the four run events), `AR-F09-26` (`Review.grant`, `Review.consents`) and `AR-F04-2` (`prompt`)
are read as fields; the fallbacks of D-F13-40 for a review without them stay for reviews written without
them. The confirmation's count of the actions that cannot be undone is counted by
the page from the review's actions (`undo: irreversible`), as the consents are where the review lists none.

**D-F13-78 — The question a run waits on, answered through the run** (`AR-F09-24`, F09 D-F09-113). An attended
run that asks stands in `PLAN` with `setup.waiting: question` and `offers` holding `answer`; row 5 of the step
table holds for it whatever the stage, as F09 D-F09-113 says, so the review's step opens on the question. The card
is read from the run's own journal: the last `question_asked` line (`outputs.card`, with its slot) that no
`question_answered` or `question_unanswered` line for that slot followed (`cards/Question.tsx`). It is drawn in its
own words — a prepared question in the knowledge base's, with each option's label; a brain's question as text,
never as markup, under the sentence that it is the brain's; a pick with every candidate and the reason one was
refused — and each option is a button, drawn only where `offers` holds `answer`, that sends
`{ "question", "option" }`: the card's name as the run's journal line names it (the prepared question's id, or
`free`, or `pick`) and the option as the card holds it (an option's id, a brain's option's own text, a
candidate's id) — values the run's document carries, copied, and nothing the person types. A refusal
(`RUN_NOT_IN_STATE`: the run no longer waits on that question) is drawn as D-F13-46 says, and every command reads
the run again. While the run waits on its question it has no review, and the step shows the question alone.

**D-F13-79 — The run's fields, read where the page draws them.** The stream's sentences (D-F13-25) gain the four run
events of `AR-F09-25`: `approved` with its grant and consents, `elevation_requested` with where the prompt is,
`progress` with the bytes of its total (a download's progress reaches the stream once F12's `Host` publishes it),
and `waiting_reboot` with its hook and what it waits until (`boot`, `sign_in`) — each from its typed fields, none
left as an event the page does not know. Setting up draws `waiting_reboot.until` beside the hook. The approval
lists, for each consent of `Review.consents`, the actions that need it and the alternates whose actions need it
(`ConsentNeed.alternates`). The page computes none of these; what it still counts itself is the actions that
cannot be undone and, for a review written before `Review.consents`, the flags of its actions (D-F13-74).

**D-F13-75 — The cards' tests, until the recordings.** The cards are tested against the documents `edge-planned`
recorded and `testdata/first-path.review.json`, with what F12 §9 and M4 add written from their shapes, through a
stand-in `Fire` that writes down each command (`cards/cards.test.tsx`, `cards/later.test.tsx`); the M2 tests of
the whole page are carried to the steps (`view.test.tsx`). The flows of D-F13-53 over the five sets replace them
where a set is recorded.

*What a setup through the page needs.* Sentences of M2's read-only page must not stand beside a server that
carries runs, words must not outlive what they say, a ranking must not be asked before the machine is measured,
and layout and focus must serve the person. Ten decisions see to it:

**D-F13-81 — The review says what is true of a server that carries runs.** M2's three sentences —
"Nobody has approved this plan, and this Fire cannot approve one", "this Fire cannot download", "this page runs
nothing" — stay for a server that does not serve `runs_write`. Beside one that does, the review's approval is the
plan's own (`Plan.approval`: who approved it and when), else "Not approved yet" with "the approval is below" where
`offers` holds `approve`; the downloads are what the plan fetches once it is approved, and the actions what the
setup carries out once it is approved.

**D-F13-82 — Words about something under way last while it is under way.** The administrator's alert is
drawn from the setup run's last `elevation_requested` until a `step_finished` of the same action follows it, and
only while the run's record is `EXECUTE` or `ROLLING_BACK`; a prompt asked again after a decline is a new alert. A
command's answer that says something is going on — "Fire is carrying the run on", "Fire is cancelling the run" —
is drawn while the run's record says so (a carried state, `EXECUTE` … `PUBLISH`; not yet `CANCELLED`), and goes
when it does not: a run that failed again says so in its own notice, and a "Carry on" on the same boot reads "The
run still waits for the computer to restart" (D-F13-41) for as long as it is `WAITING_REBOOT`.

**D-F13-83 — Fire ranks a measured machine, and step 5 says so first.** Where the server serves
`machine_class` and the class was not worked out from the saved profile (`HardwareClass.profile` is not `file`),
step 5 does not ask the judged catalogue: a quick look measures nothing, so every candidate whose speed rests on a
measured figure would be kept out (`BANDWIDTH_UNKNOWN`), which is true and useless. It says that the machine has to
be measured before Fire can rank for it, with **Measure this machine** where `profile_save` is served, and asks
once the class is read again from the saved profile. The page does not measure as part of asking: a command is a
person's press (D-F13-33). "Plan" stays where `offers` holds it, because a plan measures first.

**D-F13-84 — Copying says what happened.** A copy button selects the text it copies on the page, then
asks `navigator.clipboard.writeText`; when that ends well the button's status says "Copied", and when the browser
refuses or has no clipboard it says so and that the text is selected for the person to copy themselves. Both are
said in a polite status beside the button. Nothing else is tried (no `execCommand`).

**D-F13-85 — A list of facts lays out by its own width.** `.facts` is a container (`container-type:
inline-size`), and a fact puts its label beside its value only when its list is at least 36rem wide (`@container`),
never by the width of the window: in the 17rem column beside the canvas, in a card inside a card, and at 320
pixels, a label sits above its value. A test of the stylesheet holds the rule.

**D-F13-86 — "None yet" is a sentence, not a refusal.** `Shown` takes, beside `empty` (a sentence put
before Fire's refusal), `none`: the refusals that mean that there is nothing yet for that part, drawn as the part's
sentence alone. The calibration's `404 not_found` is one: "Nothing on this machine has been calibrated yet."

**D-F13-87 — Inline emphasis is drawn, never parsed as markup.** The contract's sentences (the
generated vocabulary, written from Fire's own documentation) and the knowledge base's prose are written with inline
Markdown, such as the `**not**` in the contract's word `kept` of `UndoKind`. `Prose` draws four of its marks — `` `code` ``,
`**strong**`, `*emphasis*` and the documentation's ``[`Name`]`` — as `code`, `strong`, `em` and `code` elements
around text nodes, and leaves every other character as written: an unpaired mark, an underscore, a link's
brackets. No HTML of a document is ever parsed. Drawn through `Prose`: a word's meaning (as before), a refusal's
sentence, a review's reasons and notes, and the knowledge base's prose — a workload's summary, a brain's limits, a
probe's or the rules' notes. A brain's own text stays plain text (F07 D-F07-7).

**D-F13-88 — The live connection gives no advice the server refuses.** Its introduction says that what
the setup run does arrives as it happens, whichever page or command carries it; it does not send the person to
`fire plan` in a terminal, which a server that holds the root refuses (exit code 4). *Not the view's:*
"How the choice was reached: `ask`" on a plan with no brain whose choice was the knowledge base's default is the
review's own `SlotReview.rung`, drawn as served; it is F09's.

**D-F13-89 — A way to the open step** (WCAG 2.4.1). Before the timeline, a link names the step shown
and moves focus to its heading. Where the timeline is stacked above the canvas (narrower than 64rem) it is drawn,
so a person at 320 pixels reaches the step without scrolling past ten others; where the two stand side by side it is
out of sight until the keyboard reaches it. It changes no address: the fragment is the session's (D-F13-32).

**D-F13-90 — A command that moves the setup takes focus with it** (extends D-F13-49). After a person
sends a command — any but a pick and a key, which keep them where they are — the next step the server's words
open takes focus at its heading, scrolled into view, as if the person had opened it; "Approve and set up" leads to
Setting up, "Plan" to the review. A step the person opens themselves in between ends it. The server's words alone
never move focus.

**D-F13-91 — A default is not a choice.** Step 3 is done when the settings store a brain a person
chose, here or with `fire brain set`; the default — plan with no brain — is what Fire does until then, and the
step table's row 12 reads it from `BrainList.selected`, which says "the brain the settings name" and is absent
when the settings store no brain (F12 D-F12-96). The page needs nothing more for its table; its brain card, while nothing is selected,
marks "No brain" as what Fire plans with until a brain is chosen, with **Plan with no brain** as its primary button.

**D-F13-92 — The stream's `setup` and `operation` events are
sentences.** A `setup` event is drawn as what the setup waits for (a word of `Waiting`) and what Fire would take now
(the words of `Offer`), and an `operation` event as the operation's own sentence of the setup's words (running,
ended at, or failed), never as an event the page does not know.

**D-F13-93 — What is set up is read again when the setup run is put down** (extends D-F13-19 and D-F13-71). A
page that reads everything only when it loads, on "Read again", after a command's answer and at an operation's
end, and on a setup run's events only `status` (a `setup` event) and the run's own documents, would leave a run
carried to its end after the last command — "Carry on" after the restart — showing the machine as it was read
while the run was carried: Ready would open on the run's record (`DONE`) and say that Fire gives no ready-made
command, and step 8 that no engine is running and nothing is set up, while `status` already has
`endpoint.examples` and the model serving, `GET /fire/v1/services` the engine and `GET /fire/v1/active` the run;
`active` would have been read last before `PUBLISH` (its `404`) and `services` before the engines were started.
The rule, and nothing besides it:

- **The run put down.** When the setup run's events say it entered a state in which Fire no longer carries it —
  it waits for a person (`REVIEW`, `WAITING_APPROVAL`), for a restart (`WAITING_REBOOT`) or for its brain
  (`PAUSED_BRAIN`), or it ended (`DONE`, `FAILED`, `CANCELLED`) — everything is read again, as "Read again" reads
  it: `status`, the knowledge base, the brains, the machine and its class, the catalogue, the workloads, what is
  served and what is active, the run's documents, and what each card reads for itself (the keys, the runs that can
  be undone, the calibration).
- **The words that follow it.** The server starts what `active.json` names only once the run it carried has ended
  (F12 D-F12-68), and publishes its `setup` words after that and after the run's journal lines (F12 D-F12-64). So
  the first `setup` event after the run was put down reads everything again too, not only `status`: by then the
  endpoint's models serve and `GET /fire/v1/services` lists their engines. A run another process carries has no
  such event; its `state_entered` alone reads again.
- **An undo** is an operation, and an operation's end already reads everything (unchanged).
- **The stream opened again after its lifetime** reads everything again, as it does after Fire stopped answering
  (D-F13-19): what was published between the two streams is not sent again.

A state the run is carried through (`PLAN`, `EXECUTE` … `PUBLISH`) and every other event (`progress`, `step_*`,
`service_state`, `approved`, …) read nothing but the run's documents, as before: a whole setup reads everything
about twice for each time the run is put down, not once for each event, and still polls nothing.

**D-F13-94 — A missing figure says why** (extends D-F13-42). A benchmark can have no generation figure: its `tg`
test absent with `TOO_SHORT` (the stand-in engine answers three tokens to an ask of 64, within a millisecond; F06
D-F06-50), where "no figure" alone says nothing. So the benchmark's table names,
beside a generation figure that is missing, its test's `absent` code (`TestRecord.absent`); and under the table
every test of a record whose `absent` is set is listed by its kind and that code, each with the contract's
sentence for it (`TestKind` and `Absent` of the generated vocabulary, written from Fire's own documentation):
`NO_USAGE`, `REQUEST_FAILED`, `NO_STREAM`, `TOO_SHORT`, `CUT`, `TEST_NOT_BUILT`, and `NOT_A_REQUEST` for `load`,
whose figure is the instance's start and not a request's. The page writes no reason of its own; a code this build
does not know is drawn, as every word of a vocabulary is, with the sentence that the page has no description for it.

**D-F13-95 — "Approve…" says what it waits for** (extends D-F13-40). On a review with a `large_download`
consent, "Approve…" pressed before the consent is ticked does nothing that can be seen: the button is disabled
until every consent is ticked (A-F13-25). So beside it, while any consent of
the approval is not ticked, a sentence names those still to be ticked by their words (`ConsentFlag`) and is the
button's description (`aria-describedby`); it goes when the last is ticked. The button stays disabled: the rule of
A-F13-25 does not change, only that the page says it.

**D-F13-96 — The recorder's stand-in can generate what it is asked for** (beside D-F13-94; F12's path
fixture). `the_recorders_fixture` (`crates/fire-cli/tests/path.rs`) hands the stand-in engine `--to-the-bound
--stream-gap-ms 2` when `FIRE_RECORD_GENERATES=1` is set, and nothing more otherwise — so the five sets recorded
from it record as before, and only a demo that sets the switch changes. With it, the benchmark's test of generation
(a streamed request that states its `max_tokens`, F06 D-F06-35) is answered with as many tokens as it asked for,
two milliseconds apart, and has a figure; the benchmark's other tests ask for one token each, and a request that
asks for no stream — a person's command — is answered as before. Without it the test stays `TOO_SHORT`, which
D-F13-94 says.

**D-F13-97 — Where Fire serves sharing, the welcome draws the switch and starting records it** (spec F18,
D-F18-10, `AR-F13-40`; supersedes D-F13-48 for such a Fire). Where `status.api_features` names `sharing`,
the page reads `GET /fire/v1/sharing` beside the rest and the welcome says what leaves the machine including the
result rows while sharing is on (`leavesSharing`), then draws the switch in a group of its own: the server's own
sentence of what is shared (`what`, drawn as its text), and a box "Share anonymous benchmark results" ticked as
`results` says — on by default. "Start" first posts `{ "results": <the box> }` to `/fire/v1/sharing` when nobody has
chosen yet (`shown_at` absent) or the person changed the box, and starts only once that was taken; a refusal is
drawn and nothing starts. A choice already recorded is not sent again. The next payload opens under the group as
the exact text F18 would send (D-F18-14). Where the document offers nothing (a Fire without a `Host`), the state is
drawn and no box. The ready step says whether sharing is on, and where to change it. A Fire that does not name
`sharing` keeps D-F13-48's sentence, which is then true. *Reason:* F18 makes sharing on by default and sends nothing
before a person has seen the switch; the welcome is where a person first sees what leaves the machine, and starting
is the moment they have seen it.

### 9.4 Every person, every language

**D-F13-49 — Accessible: WCAG 2.2 at level AA, by construction and by test.** D-F13-14 holds, and the page
that now takes input adds:

- *Forms.* Every control has a visible label; a group of choices (the intent, the workload, the restart choice)
  is a `fieldset` with a `legend`; a refused form shows a summary at its top that links to each field it is
  about, and the field says it too; nothing is asked twice in one setup (WCAG 3.3.7); there is no password and
  no puzzle (3.3.8).
- *Focus.* Moving to another step — a person's act — moves focus to that step's heading. A dialog takes focus
  on open and gives it back on close; `Escape` closes it without acting. Nothing sticky covers the focused
  element (2.4.11).
- *Announcements.* One polite live region says each state the run enters and each action that ends; one alert
  says that the system is asking for an administrator, and one says that the run stopped. Download progress is
  a `<progress>` with its words, not an announcement.
- *Size and time.* Every control is at least 24 × 24 CSS pixels (2.5.8). Nothing on the page has a time limit
  but the launch token's sixty seconds, which the no-session state explains, and a sign-in code's life
  (`expires_in_s`), which is the sign-in service's: the card states it, and a new code is one press of "Sign in"
  away (2.2.1).
- *Charts.* Each has the table of D-F13-28 beside it.
- *What it is tested with.* Structural tests over every step rendered from the recordings: one `h1` and
  headings in order, landmarks, every control named and labelled, no positive `tabindex`, focus moved and given
  back as above, the live regions present and polite; the contrast test of A-F13-11 over the new colours; a
  manual pass with a screen reader (NVDA on Windows, with Firefox and a Chromium-based browser) and with the
  keyboard alone. VoiceOver and Orca wait for macOS and Linux test machines.

*Considered and left out:* the widely used automated accessibility checker for test suites. Its licence is the
Mozilla Public License 2.0, which is not one of the permissive licences AGENTS.md rule 9 allows without a
recorded reason, and the structural tests above check the rules this page can break.

**D-F13-50 — Ready for other languages** (Fire's own interface text is localised by Fire).
English is the only language shipped in M5 (Q-F13-14); the page is built so that adding one is a file:

- *Catalogues.* `words.ts` of both folders become `src/i18n/en-GB.ts`, one object of messages typed by
  `Messages` (`src/i18n/messages.ts`). A message is a function with named parameters that returns a whole
  sentence; no sentence is put together from pieces, and a count uses `Intl.PluralRules`. A second language is
  a second file of the same type, which the compiler checks is complete.
- *Choosing.* The first of `navigator.languages` that a catalogue exists for, else `en-GB`; `<html lang>` and
  `dir` are set from it.
- *Formatting.* Numbers, sizes, moments and lists through `Intl` in that language — bytes keep their binary
  units (D-F13-16) with the language's decimal sign; moments keep the exact instant in the element.
- *Layout.* The stylesheet uses logical properties only (`margin-inline-start`, never `margin-left`), so a
  right-to-left language needs no second stylesheet; a test refuses the physical ones.
- *Text that is not Fire's.* A sentence from the server (a refusal, the vocabulary's sentences), from the
  knowledge base (a brief, a reason, a workload's title) or from a brain stays in the language it came in and is
  marked `lang="en"` (or the brain's language where F07 states it), so a screen reader reads it right; the page
  does not translate it (F12 Q-F12-17).
- *The test.* A pseudo-language made from `en-GB` by the test (accented, and about forty per cent longer)
  renders every step from the recordings at 320 CSS pixels: a sentence of the page's own that is not in the
  catalogue shows up unaccented and fails the test, and so does anything that then scrolls sideways.

Five decisions make D-F13-50 concrete:

- **D-F13-61 — `Messages` is the English catalogue's shape, widened.** `src/i18n/en-GB.ts` exports `enGB`;
  `Messages` (`src/i18n/messages.ts`) is its type with every sentence widened to `string` and every message's
  parameters kept, so English is where a message is added and another language's file is checked complete by the
  compiler — a missing message and a message with other parameters each fail `tsc` (`locale.test.ts`, by
  `@ts-expect-error`). Writing the type out by hand beside 600 lines of English would be a second list to keep in step.
  A message that takes values takes one object of named parameters; a sentence with a part the page draws inside
  it (a value, a code) is a message that returns its words and those parts as an array (`Rich`), in the
  language's order. Sizes' units are messages (`common.size`), and a count goes through `Intl.PluralRules`.
- **D-F13-62 — Choosing.** The first of `navigator.languages` whose tag a catalogue has; failing that, the first
  whose language matches without the region (`en-US` reads `en-GB`); else `en-GB`. Chosen once, when
  `locale.ts` loads, before anything is drawn; `main.tsx` sets `<html lang dir>` from it.
- **D-F13-63 — Text that is not Fire's is marked in the markup.** Two pieces of `shared/ui/pieces.tsx` carry it:
  `Theirs` (`lang="en"`) for a sentence a server, the knowledge base or a brain wrote, and `Value`
  (`translate="no"`) for a value a document holds — a name, a version, a slot, a word of a vocabulary. `Term`
  marks its word as a value and the server's meaning as theirs; an identifier is `<code>`; a moment is `<time>`.
- **D-F13-64 — What the pseudo-language test proves, and what it cannot.** `src/i18n/pseudo.test.tsx` replaces the
  English catalogue with its pseudo form (`src/test/pseudo.ts`: every letter accented, each sentence about forty
  per cent longer between `⟦ ⟧`) and draws the page over every recorded set, what was measured and the recorded
  stream: a text node with a plain letter that is not inside `code`, `pre`, `time`, `[translate="no"]` or
  `[lang]` fails, with where it is. The test document has no layout engine, so "nothing scrolls sideways at 320
  pixels" is held structurally — the stylesheet test refuses a fixed width over 20rem, a column that cannot
  shrink, and a physical direction — and is measured in a real browser at the exit demo (D-F13-54). Every step
  of §9.3 joins the test as its card is built.
- **D-F13-65 — The M2–M4 sections keep some sentences made of pieces until their card is rebuilt.** A label
  followed by a value is not a sentence and stays. A sentence joined from catalogue pieces around values (`… of
  …`, `… to …`, a figure and its unit word) is turned into one message when the card that draws it is written;
  the pseudo-language test cannot see such a join, so the review of each card checks it.
  The first conversions are in "What was measured" (the chart's caption, its table's head, the plan's own setting).

**D-F13-76 — The structural tests, and what they leave to a person.**
`src/test/a11y.ts` holds the rules a test document can check: one `h1` and no heading more than one level deeper
than the one before it (a dialog starts its own outline), the landmarks with a named `nav` and one `main`, every
button, field, `summary` and link named, every field labelled, every radio button in a `fieldset` with a `legend`,
no positive `tabindex`, every live region polite, every dialog named by its heading. `src/setup/a11y.test.tsx`
walks every step over every recorded set and every card with its commands, and checks that choosing a step moves
focus to its heading and that a dialog takes focus and gives it back, `Escape` included. The page has one polite
region for what the run does (`SetupView.tsx`); the stream's list of events is not a live region, because it
would say every event a second time; the administrator's prompt and a run that stopped are each one alert
(`SettingUp.tsx`). Every control is at least 1.5rem by 1.5rem in the stylesheet, which a test reads. The manual
pass — the keyboard alone, NVDA — is a person's, on a machine where a screen reader can be installed, and the
keyboard pass belongs with the exit demo.

### 9.5 How the view is tested

**D-F13-51 — The generator and the client learn writing.** The generator (D-F13-3) reads an operation's
`requestBody` (a closed object), a header parameter (`Idempotency-Key`), and the answers `201` and `202`; each
writing route gets an entry in the route table with its body type, and an unknown construct still stops it. The
client gains `post(route, parameters, body, { idempotencyKey? })`, which builds the address as `get` does,
sends `Content-Type: application/json` and the session (D-F13-32), and classifies the answer into the same four
outcomes (D-F13-17), with `202` a document like `200`. An idempotency key is made by `crypto.getRandomValues`,
in the shape F12 D-F12-61 states, when a person presses the button.

**D-F13-52 — Recordings of a whole setup.** The recorder (D-F13-20) records writes: for each `POST`, the request's
route, body and headers that matter (never `Authorization`), and the answer as served. New sets, each recorded
from F12's own path test (F12 §9.12), on a state root inside the source tree, against a `fire serve` with a
release trusted for development, `--artifact-source` and `--os-standin`:

| Set | Holds |
|---|---|
| `setup-first-run` | a new root: status, sync, profile, brain selected, the judged catalogue for each workload |
| `setup-elevated` | a plan at S2 with `with_grant`, the plan again at S4, the approval, the stand-in's prompt approved, `WAITING_REBOOT`, the same boot, another boot, `DONE`, a key, the endpoint's commands, the stream throughout |
| `setup-refusals` | a prompt declined; an approval with the wrong digest, a consent missing, a restart not granted; a second operation in progress; the lock held by another process; a run cancelled during a download |
| `setup-undo` | the list of runs with effects, an undo with and without the models, its report |
| `setup-rerun` | a profile swapped in through the stand-in after `DONE`: `rerun`, the new plan |

Each has its `NOTE.md` (commits, release, date, commands). One field is replaced at recording, and only one:
the text of a new data-plane key in `NewKey` becomes a string of the same shape of zeros, and `recording.json`
names the replacement — no fixture holds a credential of any kind (A-F13-4), and the replacement is mechanical
and stated, never a trim.

**D-F13-53 — Flows are replayed, the way a person would click.** `src/test/replay.ts` is a `fetch` that answers
each request with the next recorded answer for that method and route, in order, and fails the test on a request
the recording does not have or on a `POST` whose body differs from the recorded one; the recorded stream is fed
in its bytes. A flow test renders the page over a set, clicks and types through the setup as a person would —
by labels and names, never by test identifiers — and checks after each step what the page shows. So each test
proves both directions: the page draws what Fire sent, and sends what Fire was sent when the recording was made.

**D-F13-54 — The view's gate, and what "done" means in M5.** The gate of plan §6 runs typecheck, tests and
build, and now also checks the embedded copy (F12 A-F12-31). D-F13-21 stands: a step is done when the real pair
— now `fire serve` alone, the page served by it — has been run and the real documents came through. The
milestone is done when the exit demo has been seen in a real browser, with a person who has not seen Fire, on
a Windows machine through the stand-in (the step that needs an administrator, the restart) and with a recorded
profile swapped in for the second machine and for "the hardware changes", at 1470 × 695 and at 320 pixels. The
demo on two real machines of different families, and the real prompt and restart, wait for test machines. No
browser is driven by the tests in M5 (Q-F13-15).

**D-F13-66 — The table of writes, and the two token routes.** The generator
writes `Writes` (each writing route's body type and answer) and `writes` (its body's schema name, the answers that
are a document, its `Idempotency-Key` with the server's pattern, and its path parameters); `WritingRoute` is a key of
that table and is what `post` takes. The two routes that hand out a credential, `/fire/v1/launch-tokens` and
`/fire/v1/sessions`, answer `POST` too; they are named once, in the generator, and left out of the table, so the
client cannot send to one and the built page does not name the launch-token route; `session.ts` presents the
launch token at `/fire/v1/sessions` itself, and the forwarder refuses both (`ROUTE_NOT_FORWARDED`). A body is a named, closed schema or nothing; a body that may be
left out, another header, a query on a writing route and an answer other than `200`, `201` or `202` stop the
generator.

**D-F13-77 — The recorder's flows, the replay, and the sets.** The recorder records a flow (`pnpm record --flow <set>`, `scripts/flows.ts`) as a person's requests: each
read, each command with its body written beside its answer (`body_file`) and the headers that matter — `Origin`,
`Content-Type`, `Idempotency-Key`, never `Authorization` — and the stream throughout (`stream.file`), marked by how
many *commands* had been sent when each piece arrived; the page reads its documents more often than the recorder
does, so commands, not reads, are what an event is placed by. While it waits for an operation or a run, the
recorder reads `status` or the run and records none of it; a step outside the page is a pause that names it. The
one replacement is a new key's text, by `fire_key_` and 64 zeros, named under `replaced`. The replay
(`src/test/replay.ts`) answers in the recorded order per method and route, gives a document read again its last
answer, and writes down a request the recording lacks, a command sent more often than recorded, and a body that
holds another document than the recorded one (the order of a document's fields aside). The writes table names each
route's answer schema, so `recordings.test.ts` checks every recorded command body and answer against its schema
(A-F13-31), and no fixture may hold a key's text. The five sets are recorded from F12's path test (F12 §9.12);
`flows.test.tsx` runs each one.

### 9.6 Per operating system

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| The browser | current Firefox and Chromium-based browsers | the same | the same, and Safari's engine |
| Where the administrator prompt appears (D-F13-41) | the system's dialog | the system's dialog where an authentication agent runs; else the terminal Fire was started from | the terminal Fire was started from (a dialog in M7) |
| Copying a command | `navigator.clipboard` — the page's origin is loopback, which browsers treat as secure | the same | the same |
| A right-to-left language | ready (D-F13-50), none shipped | the same | the same |

**Unproven here, for want of a test machine:** the page in a browser on Linux and macOS and in Safari's engine;
VoiceOver and Orca; the real administrator prompt and a real restart seen from the page. A Windows x64 machine
proves the page in Firefox and a Chromium-based browser.

### 9.7 Acceptance criteria

- **A-F13-21** (D-F13-32) The fragment is read and removed from the address before the first request; the launch
  token is presented once, at the session route; the session token is in no DOM node, storage or console line;
  a reload, a spent token and a `401` each show the no-session state and make no further request; under `src/`,
  `Authorization` appears in `session.ts` only.
- **A-F13-22** (D-F13-31) Against a stand-in upstream: a `POST` to a writing route is forwarded with its body,
  `Content-Type` and `Idempotency-Key`; a `POST` without `Origin`, with a foreign one, above 16 KiB, or to a token
  route is refused by the forwarder and nothing is sent upstream. The build holds no file outside `assets/` but
  `index.html`, and no `data:` address.
- **A-F13-23** (D-F13-33, D-F13-34) Over every recorded status, with at least one status for each row of the
  table: the open step is the table's — among them a `DONE` run whose `offers` holds `plan` opens Ready, a run
  in `TUNE` opens Measured and one with `rerun` opens Plan again; every command drawn is one `offers` names, and
  every one it names is drawn; pressing each sends exactly the body the recording holds, built from the person's
  input and the documents' values only.
- **A-F13-24** (D-F13-35 … D-F13-38) From `setup-first-run`: the welcome on a new root; sync and measurement
  followed to their ends from the operation's events; the brains in the server's order with the selected one
  marked, and the sign-in's code and address drawn from the operation; the workloads in the release's order with
  the default chosen, one without words drawn by its id with the sentence; changing the workload asks the
  judged catalogue with it; "Plan" sends the intent, the workload and the model as chosen and no `slots`, with an
  idempotency key, and the same key again after a request that did not complete.
- **A-F13-25** (D-F13-39, D-F13-40) From `setup-elevated`: each S3 and S4 action shows its class in words, that the
  system will ask, and `elevated_because` byte for byte as the review holds it, with no sentence of the page's
  added to it; `with_grant` shows a
  button that plans again at that class with the same choices; an action that cannot be undone says so in
  words; "Approve" is disabled until every consent is ticked; the confirmation's counts are the review's; the
  approval sends the plan's digest, the ticked flags and the restart choice, and nothing else.
- **A-F13-26** (D-F13-41) From the recorded stream: each state and action drawn in order with its state; a
  download's bytes as sizes; `elevation_requested` as one alert naming where the prompt is; a declined prompt
  with "Carry on" and "Undo" from `offers`; `WAITING_REBOOT` with the hook set and with none; "Restart now" only
  where offered; a run carried by another process drawn with no command; cancel behind a confirmation.
- **A-F13-27** (D-F13-42, D-F13-43) The calibration drawn from its document; each benchmark figure beside the
  plan's estimate with the evidence level first and no figure the page computed; the endpoint card's commands
  with a key just made in place of `<key>`, the key's text shown once and held nowhere but the card.
- **A-F13-28** (D-F13-44 … D-F13-46) From `setup-undo`: the runs with effects in order, the undo's confirmation
  with and without the models, its report as `fire undo` prints it. From `setup-rerun`: the step that offers a
  new plan, and the request it sends. From `setup-refusals`: every refusal with its sentence, code, reason and
  exit code, `holder` and `holder_pid` named where present, and no command retried by the page.
- **A-F13-29** (D-F13-49) The structural tests over every step pass; the contrast test passes over every colour
  in both themes; every control is at least 24 × 24 pixels in the stylesheet; the manual pass with a browser and
  a screen reader is made and its findings recorded.
- **A-F13-30** (D-F13-50) A catalogue missing a message does not compile; the pseudo-language renders every step
  at 320 pixels with no sentence of the page's own left unaccented and nothing scrolling sideways; the stylesheet
  has no physical direction property; text from the server, the knowledge base or a brain carries its `lang`.
- **A-F13-31** (D-F13-52, D-F13-53) Every recorded body and every recorded request body validates against the
  schema the OpenAPI document gives it; no fixture holds a token or a key's text, and the one replacement is
  named in its `recording.json`; the flow tests of the five sets pass over the replay, and fail when a body sent
  differs from the recorded one.
- **A-F13-32** (D-F13-54) The exit demo, seen in a real browser on a Windows machine with the real `fire serve
  --open`, on the stand-in, by a person who had not seen Fire: every clause of the milestone's demo, with the two
  machines stood in for as D-F13-54 says, at 1470 × 695 and at 320 pixels.
- **A-F13-33** (D-F13-51) The generator reads the OpenAPI
  document of F12 §9 and writes the body types, the header parameter and the writing routes; generating again
  gives the files on disk; an unknown construct still stops it. `post` sends only to a writing route of the
  table, with the route's body type, and classifies `202` as a document.
- **A-F13-34** (D-F13-81 … D-F13-92) Over the recorded sets: a review beside `runs_write` says none of M2's three
  read-only sentences, and the approval is the plan's or "not approved yet"; the administrator's alert is gone once
  its action finished and while the run waits for a restart, failed or is done, and "carrying the run on" once the
  run failed; step 5 on a class not worked out from the saved profile asks for nothing and offers **Measure this
  machine**; a copy says "Copied", and a refused one says so and leaves the text selected; the stylesheet lays a
  fact out by its list's width; the calibration's `404` is one sentence; `**not**` is a `strong` element and no
  document's text becomes markup; the live connection names no command; a link reaches the open step; after
  "Approve and set up" and after "Plan", focus is on the heading of the step that opened; with no brain selected
  the brain card marks the default; `setup` and `operation` events are sentences.
- **A-F13-35** (D-F13-93 … D-F13-95) Over `setup-elevated`'s documents and stream, with the server's documents
  moving from the restart to `DONE` underneath the page and neither a command nor "Read again" pressed: the setup
  run's `state_entered` into `DONE` reads everything again, so Ready shows the endpoint's command with `<key>` and
  step 8 the model's engine and the slot `active.json` names; the `setup` event after it reads everything again, so
  what changed between the two is shown; `progress`, `step_finished` and a state the run is carried through read
  nothing but the run's documents. The benchmark's missing generation figure names `TOO_SHORT`, and every test whose
  `absent` is set is listed with its kind and the vocabulary's sentence for its code. With a consent not ticked, a
  sentence beside the disabled "Approve…" names it and describes the button; once it is ticked the sentence is gone.

### 9.8 Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F13-14** | Which languages after English, and in which order? | English only in M5. The page is ready for any (D-F13-50); a language is added when its words are written and reviewed by someone who reads it. |
| **Q-F13-15** | Should the gate drive a real browser? | Not in M5: it would download a browser into the gate, which D-F13-2 avoided; the replayed flows (D-F13-53) prove the page against Fire's documents and the exit demo proves it in a browser. Revisited with the desktop shell (M7), which needs a window test of its own. |
| **Q-F13-16** | Should the page show a download's speed and the time left? | Not unless the event states them: a speed the page works out from two readings is a figure nobody else reports. A `progress` that carries a rate is asked of F09 when it is wanted. |
| Q-F13-1 | (M2) The page and the token. | **Answered in M5:** the page presents its own session (D-F13-32, F12 D-F12-54). |
| Q-F13-7 | (M2) Which language? | **Answered in M5:** English, with the page ready for others (D-F13-50, Q-F13-14). |
| Q-F13-9 | (M2) Should a licence's address be a link? | **Answered in M5:** yes, with the whole address as its text, no referrer and a new tab — and so is the sign-in address (D-F13-37). |
| Q-F13-12 | (M2) When a review is ready the page opens that run. | Stands: the run just made is the one the person is waiting for, and in M5 they made it. |

## 10. The knowledge base's requests — what the page says

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. The page decides nothing
(the index's "no decision logic" for this spec): each sentence below is drawn from a member of a document the
server sends, and is written with the spec that builds that member.

**D-F13-98 — Five things the plan's cards say, each from a stated member.**

| Where | Says | From |
|---|---|---|
| a model's line, in the plan, the catalog and the review | "Not yet tested" — nobody here has run it. What is known: the file, its size and digest from the hub at a commit, and its licence "as its uploader tagged it". What is not: that the engine loads it, its chat template, tool calling, its quality | a candidate's own members (`R-K13-3`; F09 D-F09-142) |
| a speed estimate's "why" | "derived from open community measurements", with the count of rows; never an address | `SpeedBasis`'s reference kind (`R-K14-1`; F06 D-F06-93) |
| each device of the memory plan | how full it is: the share, and one of the page's words for the label's id (`room`, `snug`, `tight` today; an id the page has no word for shows the share alone) | the plan's fill label (`R-K14-6`; F06 D-F06-94) |
| the engine's part of the review | "not offered here: <a fix article's title>" for each build kept off this machine | F09 D-F09-143 (`R-K11-11`) |
| the same | the switches the engine is always started with off, each with its reason | F09 D-F09-143 (`R-K11-15`) |

Each is text in a table as well as in the card, at 320 px as at desktop width, and every sentence
is in the page's catalogue of strings (`apps/web/src/i18n`). A candidate's line is never styled
as a recommendation.

**D-F13-99 — A tier candidate's line, and nothing on it that reads as advice** (`R-K13-3`, `R-K13-8`). Row
one of D-F13-98, drawn from the `untested` member of a
candidate of the review, of the catalogue's document and of a slot's status (F09 D-F09-142, F12 D-F12-144).
In this order, each as text:

1. **"Not yet tested"**, as the first words of the line, in the same weight as the model's name and never
   as a badge that could be read as a mark of quality. The sentence under it: nobody here has run this
   file.
2. **What is known:** the repository and its commit, the file, its size and its digest — from the hub, at
   that commit. **What is not:** that the engine loads it, its chat template, tool calling, its quality.
   Where the plan is made "like" a curated model, or the candidate says what it was made from, the line says
   which.
3. **The licence block** (F05 D-F05-42): the tier's own sentence, word for word; "tagged `<tag>` by its
   uploader"; the model's own licence where the tier names it, and that the terms shown are the model's
   where they are; for every class but a permissive one, what the licence restricts, word for word, then the
   step the class asks — a notice, an acceptance, or that the class is off until the person switches it
   on — in the page's words for the step, with the class's own sentence; and a link to the repository's page
   on the hub, named as the place the licence text is. The page writes no sentence about any licence
   itself, and shows a class it has no word for by its word.
4. **What the memory and the speed rest on**, from the plan's notes: that the cache of the context was not
   counted, and whose size class was taken, where they apply.

The approval lists `untested_model` among the plan's consents as one checkbox, whose label says that the
model has not been run by the project and that the person asks for it anyway. A class's acceptance is its
own checkbox, as for a curated model. Nothing about a tier candidate is ticked for the person.

**D-F13-100 — A model named by its repository, and the untested ones asked for.** Step 5 of the page takes a
hub repository where it takes a model, and has one switch, off: "Show untested models too". With it on, the
review lists the taken tier candidates after every curated one (F09 D-F09-142), each with the line of
D-F13-99 and the button of D-F13-102. A tier that is not on the disk is offered with its size as a button
that fetches it (F12 D-F12-145); the page fetches nothing by itself.

- **A-F13-38** (D-F13-99, D-F13-100) Over a recorded review that holds a tier candidate of a class that asks
  an acceptance: the line begins with "Not yet tested", holds the tier's sentence and the licence's `says`
  as the document carries them, names the step and links the repository's page; at 320 px every part is
  text, in order; a class the page has no word for is shown by its word; the approval has one checkbox for
  `untested_model`, unticked; the switch is off and the list holds no tier candidate until it is on.

## 11. What the browser suite checks in the review

The suite is F20's (spec F20, §9.4); what it shows in this page is in its §9.11, and asked of this spec as
`AR-F13-F20-1`.

**D-F13-101 — A plan made again with a wider permission keeps the model the person chose.** "Plan again with
this permission" (D-F13-39) asks for a new run, and Fire plans a run from what its request says. A request that
names only the intent, the workload, the device and — only where the first plan was asked for with one — a model
leaves out a model chosen afterwards on the review (D-F13-41, `POST …/picks`), and the new plan would go back to
the knowledge base's own choice without a word. So the request names the review's chosen model where the review
holds one slot and its choice is the person's (`chosen_by: user`). Where a plan holds several slots the request's
one `model` cannot say which slot it is for, and nothing is carried: that waits for a request that names a model
for each slot, which is F12's to give. "Plan again", below the approval, is unchanged — it plans from the choices
of step 5 as they stand. *Reason:* a person who replaced the recommended model and then widened the permission
would otherwise be shown, and could approve, a plan for a model they had turned down.

**D-F13-102 — The button that chooses another candidate is named in one sentence.** Each of the other candidates
has the button "Choose this one instead". A name for a screen reader put together from that text and a
hidden piece, ": <model>", is read with a gap before the colon. So the name is one sentence of the
catalogue, `reviewCard.pickNamed` ("Choose this one instead: <model>"), given as the button's label; it begins
with the text that is shown, so someone who speaks what they see names the button.

- **A-F13-37** (D-F13-101, D-F13-102) Over `setup-elevated`'s first review: with its slot chosen by the person,
  "Plan again with this permission" sends `{kind, intent, model, max_class}` with that model; as recorded, chosen
  by the knowledge base, it sends no `model`; each other candidate's button is labelled by `pickNamed` with its
  model and shows the sentence without it (`src/setup/pick.test.tsx`). In the browser, the plan made again with
  the permission is for the model chosen on the plan before (the journey of spec F20, §9.4).

**Known and not yet mended:**

- *The administrator's notice on a step of class S4.* `StepShown` draws "the system will ask for an
  administrator for it, because …", with the review's `elevated_because`, for a step of class S3 only; a step of
  class S4 that also needs an administrator shows the notice of the restart alone, and its `elevated_because` is
  never drawn. The confirmation still counts the requests.
- *A document read again draws its part again.* `Shown` is keyed on the answer, by design (a new answer is a new
  document), so every reading — after any command, and whenever Fire says something ended — makes anew
  everything drawn from that document: a ticked consent is unticked, a chosen update mode is put back, an opened
  list is folded, an open confirmation is closed, and the keyboard's place is lost.

## 12. The setup view's list of events

The sets are recorded again by spec F20's recording-drift gate (F20 §9.5); what that shows in this page is in
F20's §9.11.

**D-F13-103 — The setup view lists what a setup did, and not what Fire sends the dashboard on the same
stream.** Fire keeps one stream for every page. Beside a setup's events it carries, for the dashboard, a whole
document as it stood when something changed — `status` and `services` (F12's `status_events`) — and the machine's
readings every ten seconds (`sample`, F18). A setup view that kept every event for its list "What arrived", and
drew an event it does not know as it was sent (D-F13-25), would fill the list with `sample` and with whole status
documents as raw text, each under "An event this page does not know yet"; and since the list keeps its newest
fifty, they would push the run's own events out of it. Sets of a whole setup recorded from a current Fire show it.
So the setup view leaves those three out of its list (`NOT_OF_A_SETUP`, `src/shared/api/events.ts`). Nothing else changes: it reads its
documents again when `setup` and `operation` say so, and an event of a kind neither view knows is still shown as
it was sent. *Reason:* the list answers "what did the setup do"; a document as it stood and a reading of the
processor are not an answer to that, and the dashboard draws both where they belong.

- **A-F13-38** (D-F13-103) Over `setup-elevated`, with `hello` and every `status`, `services` and `sample` its
  stream recorded handed to the page: the page says the stream is open, its list says that nothing has arrived,
  and nothing is shown as an event the page does not know (`src/setup/flows.test.tsx`). The stream of that set,
  as the view keeps it, draws no such event either (`src/setup/demo.test.tsx`).

## 13. A plan a policy left to a person

**D-F13-104 — On each step a policy left to a person, the review says that nobody has verified its variant, and
why the policy left it** (F19 D-F19-78, D-F19-85). A policy that approves by itself never approves a system change
that nobody has verified. A person may still approve that change on this page, so the page must say what they are
consenting to on the change itself, and not only in the server's log. Where the review holds `policy_refusal`, the
page draws two things:

- *Beside the approval*, after "Not approved yet": that the policy in force did not approve this plan, with its
  sentence as Fire wrote it and its code.
- *On each step the refusal names*, before the step's facts: that the policy in force left this step to a person
  because nobody has verified its variant. The variant and the recipe are shown by their ids. The provenance is
  shown as a word with the server's sentence (`ProvenanceStatus`), or, where the release states none, the page
  says so. A fact "Provenance" among the step's facts carries the same word.

Everything is read from the refusal: the page works out nothing. A review without the member, and a step the
refusal does not name, are drawn as before. The server's sentence is marked as the server's, and the variant and
the recipe as identifiers. Every other word comes from the page's catalogue of strings.

- **A-F13-39** (D-F13-104) The test draws the review that `fire serve` wrote for F19's A-F19-48
  (`apps/web/testdata/policy-refusal.review.json`; that test holds the file to what the host wrote). The step the
  refusal names shows `derived` with its sentence, its variant and its recipe, and says that the policy left it to
  a person. The approval shows the policy's sentence and `CONSENT_MISSING`. No other step shows any of it. The same
  review without `policy_refusal` shows no such notice.

## 14. No warranty, said before the start

**D-F13-105 — The welcome says that Fire comes without a warranty.** The last line of the welcome's list
(D-F13-35) says that Fire is free software, comes as is, and is used at the person's own risk, and asks them to
read the plan and to keep a backup. It asks for no tick and blocks nothing: the Apache License 2.0 says the same
and is what binds. The desktop app's About page says it in one sentence (F16 §9), and so do the Windows
installer's first page, the last lines of `install.sh` and `install.ps1` (F17), `fire --help`, and `fire setup`
where it asks whether a plan is carried out (F15). `docs/warranty.md` says what it covers, security incidents
included. *Reason:* a person who never opens `LICENSE` should know this before Fire changes their machine.
*Rejected:* a box to tick, which would make a licence text an obstacle to a program that needs no account.

- **A-F13-40** (D-F13-105) The welcome of a new root holds the sentence, and "Start" works without another
  press (`src/setup/cards/cards.test.tsx`); the About page holds its own (`apps/desktop/ui/src/pages.test.tsx`).
