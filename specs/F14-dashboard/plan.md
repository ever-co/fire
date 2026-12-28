# F14 — Dashboard: plan

How [spec.md](spec.md) is built. M7 only. The dashboard is pages over routes that are partly specified by other
specs (§4); the order below builds first what already has a route, so that each step ends with pages that ran
against a real server.

## 1. Layout

```text
apps/web/src/
  App.tsx                  the frame: header, the two areas, D-F14-1's rule (F13's file, AR-F13-F14-1)
  dashboard/
    Dashboard.tsx          the area: navigation (D-F14-2) and the open page
    area.ts                which area opens for which status (D-F14-1), a pure function with its test
    pages/
      Overview.tsx         D-F14-10
      Models.tsx           D-F14-11
      Services.tsx         D-F14-12
      System.tsx           D-F14-13 (GPU and system)
      Usage.tsx            D-F14-14
      Benchmarks.tsx       D-F14-15
      Runs.tsx             D-F14-16 (F13's components)
      Connect.tsx          D-F14-17
      Settings.tsx         D-F14-18, D-F14-19
    parts/
      chart/Series.tsx     D-F14-20: the SVG, the legend and the table, from one series document
      chart/geometry.ts    scales and ticks: the one place numbers are worked out, for drawing only
      Offers.tsx           D-F14-8: a row of buttons from a document's `offers`, each with its confirmation
      Confirm.tsx          D-F14-9: the dialog
      Alert.tsx            an alert with its code and, from the table of D-F14-10, where it opens
      NotServed.tsx        D-F14-5: the one sentence for a feature the server does not name
      limits.ts            the page's own limits (records compared, points drawn)
    discipline.test.ts     A-F14-3, A-F14-4: the forms D-F14-6 forbids, the components D-F14-4 forbids
    *.test.tsx             one per page, over the recordings and the replayed flows
  i18n/en-GB.ts            gains `dashboard: { … }` (F13 D-F13-50)
apps/web/fixtures/
  dash-served/ dash-measured/ dash-usage/ dash-gpu/ dash-settings/ dash-refusals/   D-F14-23
```

Nothing is added under `src/shared` for the dashboard without F13's spec saying so (`AR-F13-F14-1`): the frame, the
session, the client, the stream, `format.ts` and the catalogue are F13's. Two things the dashboard needs from
the stream are additive and small: the client's event dispatcher learns the names `status`, `services` and
`sample` from the generated vocabulary, and each page subscribes by name.

## 2. Types

Every document type is generated (F13 D-F13-3) from the server's OpenAPI document; the dashboard writes three of
its own:

| Type | Used for |
|---|---|
| `Page` | the closed list of the nine pages, in the navigation's order |
| `Area` | `setup` \| `dashboard` |
| `SeriesView` | what `parts/chart` draws: the document's series with their points, and the scales `geometry.ts` worked out — never a value the document did not hold |

`offers` is read as the generated type gives it; each act is the generated route for it. A new act is a new
route in the OpenAPI document before it is a button here.

## 3. How a page is built

Each page is the same four steps, and a page that does not follow them fails its test:

1. *Feature.* `status.api_features` names the part's feature (§6.1 of the spec), or the part is `NotServed`.
2. *Read.* `get(route)` on open, on "Read again", on the events of D-F14-7, and on the stream opening again;
   each part draws its own outcome (D-F13-17), so one refused part does not blank the page.
3. *Draw.* In the document's order, each figure through `format.ts`, each word with the server's sentence.
4. *Act.* `Offers` draws exactly the document's acts; a press opens `Confirm` where D-F14-9 says so, then
   `post(route, parameters, body)`; the answer is drawn as asked (`202`) or as the refusal it is.

## 4. Order of work, and what each step waits on

| Step | What | Routes it needs | Waits on |
|---|---|---|---|
| 1 | the frame and the area (`App.tsx`, `area.ts`), the navigation, `NotServed`, `Offers`, `Confirm`, the discipline test; Runs (F13's components) | M5's | F13 §9 |
| 2 | Overview (status, endpoint, alerts), Services (list, acts, log), Connect (keys, examples, the two settings) | `capabilities`, `alerts`, `status`/`services` events, services acts and logs, settings | `AR-F12-F14-1` … `-5`, `-8`; `AR-F11-F14-1`, `-2` |
| 3 | Models (residency, store, remove; the judged catalogue) | M6's residency routes, the store | F11 §11; `AR-F12-F14-6`, `AR-F05-F14-1` |
| 4 | the chart part; GPU and system; Usage | series, usage, `sample` | F18's spec and code; `AR-F18-F14-1` … `-3` |
| 5 | Benchmarks (records, compare, run) | `benchmarks` | `AR-F12-F14-7`; F15's `fire bench` |
| 6 | Settings (updates, sign-in, kb, brain, what for, folder, sharing) | settings, update, sharing | F17's and F18's specs and code; `AR-F12-F14-8` … `-10` |
| 7 | the recordings of D-F14-23, the replayed flows, the exit demo in a browser and in F16's window; `docs/dashboard.md` | all | F16's window for the second half |

A part whose route is not built yet is built against its proposal in §6 of the spec only when the
receiving spec has accepted the shape; otherwise it waits, drawn as `NotServed`. A recording is never
made from a hand-written server.

## 5. The gate

The view's gate of F13 (plan §6 there: typecheck, test, build, the embedded copy) is the gate here; it runs
whenever `apps/web` or the OpenAPI document changes. `crates/fire-server/web/` is regenerated by `embed`
after every page change and checked in with it (F12 A-F12-31); a conflict there is regenerated, never merged
by hand.

## 6. Risks

| Risk | What is done about it |
|---|---|
| The shapes F17 and F18 write differ from this spec's proposals | the pages draw the generated types; a differing shape is a change of the dashboard's drawing, never of their documents (spec §6, first paragraph) |
| A part needs a figure the document does not carry (a total, a duration) | it is asked of the owning spec (D-F14-6) and drawn as "not reported" meanwhile — never computed here |
| GPU charts with no real card at hand | replayed recorded readings (D-F14-23); the live proof waits for a test machine with a card, and the exit demo says so |
| Thirty days of ten-second samples overwhelm a chart | the server reduces each range to its step (`AR-F18-F14-1`); the page draws at most 2 000 points and otherwise only the table |
| The page in WebKitGTK of Ubuntu 22.04 lacks a feature the build uses | the build's target is that engine (spec §5) and a test reads the built file; the run in that engine waits for a Linux test machine |
| The discipline test is too blunt (a literal the chart needs) | the numbers live in `parts/`, which the test reads with the chart's own rule; the rule is changed in this spec before the test is |
| Two changes edit `apps/web` at once (F13's M5 code and this) | the dashboard starts after F13 §9's first code is in, and each change takes in the latest `develop` before it is merged |
