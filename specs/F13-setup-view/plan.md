# F13 — Setup view: plan

How [spec.md](spec.md) is built. M2 only; what M5 adds is outlined in §7.

## 1. Layout

```text
apps/web/
  package.json            ever-fire-web; scripts: dev, build, preview, typecheck, test, generate, record
  index.html              the one page; no remote resource
  vite.config.ts          Solid, the forwarder, the build's content-security policy, the tests
  tsconfig.json
  dev/                    runs in Node, on a developer's machine; never built into the page
    forwarder.ts          D-F13-10, D-F13-11: the checks, the session, the forwarding
    forwarder.test.ts
  scripts/
    generate-api.mjs      D-F13-3: fire-v1.gen.ts and vocabulary.gen.ts from the OpenAPI document
    openapi-to-ts.mjs     the generator itself, as a function, so a test can call it
    record-fixtures.mjs   D-F13-20: records a set of fixtures from the running pair
  fixtures/<set>/         recordings: bodies as served, recording.json, NOTE.md
  src/
    main.tsx              mounts the setup view
    shared/               F13's and F14's common ground
      api/fire-v1.gen.ts        generated
      api/vocabulary.gen.ts     generated
      api/client.ts             one GET, four outcomes (D-F13-17)
      api/stream.ts             the event stream over fetch (D-F13-9)
      api/events.ts             a run's six kinds of event, told from any other by their type (D-F13-25)
      api/forwarder-document.ts the forwarder's own document: one type, used by both ends
      format.ts                 bytes, counts, ranges, moments (D-F13-16)
      styles.css                the one stylesheet (D-F13-14)
      ui/                       Outcome, Fact, Term: the three pieces every section uses
    setup/                F13
      (words.ts)          moved in M5 to src/i18n/en-GB.ts (D-F13-50)
      SetupView.tsx       the page: header, navigation, sections
      sections/           Status, Machine, Knowledge, Brains, Minimum, Catalogue, Judged, Runs, Review, Plan,
                          Candidate (one candidate, drawn one way), Stream
    test/                 the helpers tests share: fixtures that fail when missing, a document to render into
```

`src/dashboard` is F14's and does not exist yet.

## 2. Types

Nothing here is written by hand except the three types that are this view's own.

| Type | From | Used for |
|---|---|---|
| `components["schemas"][…]` | generated | every document the view draws |
| `Routes` | generated | route → the document it returns; `get()` is typed by it |
| `vocabulary` | generated | a closed vocabulary's words, in order, with the server's sentence for each |
| `facts` | generated | every fact of the machine profile by its path, with the document's sentence for it (D-F13-26) |
| `Outcome<T>` | this view | `document` \| `refused` \| `unreachable` \| `unexpected` (D-F13-17) |
| `ForwarderDocument` | this view | `{forwarder: {reason, message}}`; one definition for the forwarder and the client |
| `StreamState` | this view | `connecting` \| `open` \| `waiting` \| `refused` \| `unreachable`, with what `hello` said |

### The generator

`openapi-to-ts.mjs` walks `components.schemas` and `paths`. It knows exactly the constructs the document
uses and stops on any other:

| Construct | Becomes |
|---|---|
| `$ref` | the named type |
| `type: object` with `properties`, `required` | an object type; a property not in `required` is optional |
| `additionalProperties: true` or a schema | an index signature beside the named properties |
| `type: array` with `items`; with `minItems == maxItems` | an array; a tuple |
| `type: array` with `prefixItems`, closed by `items: false` or by its counts | a tuple of exactly those places; one that may hold more is an error |
| `type: string \| integer \| number \| boolean \| null`, or a list of them | the primitive, or their union |
| `const`; `enum` | a literal; a union of literals |
| `oneOf`, `anyOf` | a union |
| `oneOf` beside `properties`, every member an object | the shared fields, and one of the alternatives: a tagged union with common fields |
| a route's query parameter, as a closed vocabulary or a string with a pattern | an entry of the route's `query` in the table, and of `Queries`; one that could hold anything is an error |
| `description`, `default`, `format`, `minimum`, `maximum`, `pattern`, `title`, `examples` | read for comments or ignored; they do not change a type |

A keyword outside this table is an error that names the schema. That is the point of writing it: a
generator that turned a construct it did not understand into `unknown` would let a guess through the type
check.

## 3. The client

`get(route, params?, { query? })` builds the address from the generated route table — the only place an
address is made — substitutes a run id after checking it against the server's own pattern for one, adds a
query only of the parameters the route declares (each value checked against the contract's vocabulary or
pattern for it; anything else and no address is made), sends `GET` with `Accept: application/json` and no
credential, and classifies the answer:

1. the request did not complete → `unreachable` (said by the browser);
2. the body is the forwarder's document → `unreachable` for `SERVER_NOT_REACHABLE`, `TOKEN_NOT_READABLE`,
   `STATE_ROOT_NOT_NAMED`, `SESSION_REFUSED`; `refused` by the forwarder for its four checks;
3. `2xx` and JSON → `document`;
4. JSON with an `error` that has a `code` and a `message` → `refused`, with Fire's body as it is;
5. anything else → `unexpected`, with the status and nothing from the body.

The view reads each resource through a Solid resource of its own, so one section's outcome never decides
another's.

## 4. The forwarder

A Connect-style handler, installed by a Vite plugin with `configureServer` and `configurePreviewServer`,
before Vite's own handlers, for paths under `/fire/v1`.

```text
request ──► method? ──► Host? ──► Origin / Sec-Fetch-Site? ──► session ──► upstream GET ──► pipe back
              405         403            403                     │              │
                                                                 │              └─ 401: new session, once
                                                                 └─ STATE_ROOT_NOT_NAMED / TOKEN_NOT_READABLE /
                                                                    SERVER_NOT_REACHABLE / SESSION_REFUSED (502)
```

- **Settings**, from the environment of the process that starts Vite: `FIRE_STATE_DIR` (the state root whose
  `admin.token` is read — the variable the `fire` command itself reads), `FIRE_WEB_API_PORT` (Fire's port,
  default 3473), `FIRE_WEB_PORT` (the development server's port, default 5173; the preview server's is one
  higher). No setting names a host.
- **The session.** `POST /fire/v1/launch-tokens` with the admin token, then `POST /fire/v1/sessions` with the
  launch token, both without a body. One session is opened at a time, however many requests are waiting for
  it. The token file is read again each time a session is opened, so a state root that was created anew is
  picked up.
- **Upstream headers.** `Host`, `Authorization`, `Accept`, `Connection: close`. Nothing else.
- **Downstream headers.** The upstream's `Content-Type`, `Cache-Control`, `X-Content-Type-Options`,
  `Cross-Origin-Resource-Policy`, `Referrer-Policy` and `WWW-Authenticate`; never an `Access-Control-*`.
  The upstream's content-security policy is passed on too: it is right for a document, and the page's own
  comes from its own response.
- **Streaming.** The upstream body is piped, not buffered; when the browser goes away the upstream request is
  ended, so a closed tab frees its stream on the server.
- **Vite.** `server.host` and `preview.host` are `127.0.0.1`, `strictPort` is on (the `Host` check names the
  port), and `cors` is off.

## 5. Phases

1. **The contract in.** The generator, the generated files and their test.
2. **The pair.** The forwarder and its tests; then the real pair, and the recorder; the first sets of
   fixtures: a synced root, a root with nothing synced, the refusals, the server stopped.
3. **The page.** The client and the stream reader against the recordings; then the sections, each with its
   outcomes; the stylesheet; the words.
4. **The other channel.** A `fire` built with `FIRE_CHANNEL=beta`, the same pair, its recordings.
5. **What arrives.** Each of the three waiting pieces as it becomes available: new types, a new recording, the
   part that draws it.

## 6. What the gate needs

The gate (`.github/workflows/ci.yml`) builds and tests the Rust workspace. To hold `apps/web` to this spec it has
one more job:

```text
needs:    Node 24 or later; pnpm at the version the root package.json pins (9.15.0)
install:  pnpm install --frozen-lockfile --filter ever-fire-web...
run:      pnpm --filter ever-fire-web typecheck
          pnpm --filter ever-fire-web test
          pnpm --filter ever-fire-web build
when:     a change under apps/web/**, crates/fire-server/openapi/**, pnpm-lock.yaml or package.json
```

This job needs **no** Rust toolchain, no built `fire`, no browser and no network beyond the package registry: the
tests run against the recordings and against stand-in sockets on the loopback address. The path
`crates/fire-server/openapi/**` matters most: a change to the contract must run this job, because
`generated.test.ts` is what turns such a change into a failure here (A-F13-3, A-F13-4). The root
`pnpm typecheck` and `pnpm build` already reach the application through Turborepo.

## 7. Later milestones, in outline

| Milestone | Adds |
|---|---|
| M3 | run events drawn from F09's types; a new reading when one arrives; progress |
| M5 | the timeline and the canvas cards; the pickers wired to the judged catalogue; the review with its candidates and reasons; approve, edit, cancel, undo; the page's own session from a launch token; the assets served by `fire-server`; localisation |
| M7 | the dashboard pages (F14) and the desktop shell (F16) around the same application |

The M5 row is spec §9, built as §8 says.

## 8. M5 — the view, complete (spec §9)

### 8.1 Layout, what changes

```text
apps/web/
  scripts/
    embed.ts              D-F13-31: copies dist/ to crates/fire-server/web/ with manifest.json; --check compares
    openapi-to-ts.ts      D-F13-51: requestBody, header parameters, 201 and 202
    record-fixtures.ts    D-F13-52: records writes; replaces a new key's text, and names the replacement
  dev/forwarder.ts        D-F13-31: POST to writing routes, its four checks
  fixtures/
    setup-first-run/  setup-elevated/  setup-refusals/  setup-undo/  setup-rerun/     D-F13-52
  src/
    i18n/                 D-F13-50
      messages.ts         the Messages type
      en-GB.ts            every sentence of the page (from setup/words.ts and shared/words.ts)
      locale.ts           the language chosen, lang and dir, the Intl formatters
    shared/
      api/session.ts      D-F13-32: the fragment, the session, the only Authorization
      api/client.ts       get, and now post (D-F13-51)
      api/command.ts      the idempotency key; what a command's outcome means for the page (asked, refused)
      format.ts           through locale.ts
    setup/
      SetupView.tsx       the timeline and the canvas; the step table of D-F13-34
      steps.ts            D-F13-34: the table, a pure function of the server's documents
      cards/              Welcome, Knowledge, Brain, Machine, WhatFor, Review (with Approval), SettingUp,
                          Measured, Ready, Undo, PlanAgain, SentToBrain
      sections/           M2–M4's parts, reused by the cards (Candidate, Judged, Review, Measured, …)
    test/
      replay.ts           D-F13-53: the recorded fetch and the recorded stream
      flows/*.test.tsx    one flow per set of fixtures
      a11y.ts             the structural checks of D-F13-49
      pseudo.ts           the pseudo-language of D-F13-50
```

No dependency is added: `crypto.getRandomValues`, `history.replaceState`, `<dialog>`, `<progress>`,
`navigator.clipboard` and `Intl` are the platform's.

### 8.2 Order of work

1. **The contract and the client**, once F12's bodies and the regenerated OpenAPI document are there: the
   generator, `post`, the session, the forwarder, and the catalogues — so that every card written afterwards
   writes its sentences into `en-GB.ts`.
2. **The page in the binary**, with F12's half (F12 D-F12-77).
3. **The recordings and the replay**, once F12's path test runs: every card after this is written against a
   recording, test first.
4. **The cards**, in the order of the setup.
5. **The person**: the manual accessibility pass, the exit demo, `docs/setup-view.md`.

Pieces that wait on another spec (`AR-F09-24` … `AR-F09-26`, `AR-F04-2`, `KR-63`) are drawn from the field when
it is there and with the stated fallback of their decision when it is not; a fallback is named in the spec
(D-F13-74) and dropped once the field exists.

### 8.3 Risks

| Risk | What is done about it |
|---|---|
| The page grows a second idea of where the setup stands | the step table is one pure function of the server's words with a test over every recorded status, and every command comes from `offers` (A-F13-23) |
| Writes make the view's tests slow or brittle | flows replay recordings; nothing waits for time; a request the recording lacks fails at once with its route |
| A key or a token reaches a fixture | the recorder never records `Authorization` or the token routes and replaces a new key's text by rule; A-F13-31 reads every fixture for every token shape |
| The pseudo-language test is noisy | it checks two things only — a sentence not from the catalogue, and sideways scrolling at 320 pixels |
| The embedded copy drifts between Windows and Linux builds | F12 plan's risk table; the `--check` of `embed.ts` runs in the view's gate |
| The exit demo needs two machines | one machine and a recorded profile in M5 (D-F13-54); the second family's run waits for a test machine of that family |
| A run carried on after the last command leaves the page as it read it while the run was carried | everything is read again when the setup run is put down and at the server's `setup` words after it (D-F13-93), proved by a test that moves the server's documents to `DONE` under the page with no command and no "Read again" (A-F13-35) |
