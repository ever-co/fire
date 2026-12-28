# Recordings

Every file in these folders was **recorded from a real `fire serve`**, through this application's development
forwarder, against a scratch state root (spec F13, D-F13-20). Nothing here was typed in or trimmed, and each body
is kept exactly as it was served, but for a key made while recording and for the path of the saved machine profile,
which the recorder writes as `C:\fire\state\machine\profile.json`: `apps/web/.gitattributes` keeps Git from touching
the bytes.

A set is one folder:

| File | Holds |
|---|---|
| `NOTE.md` | which Fire commit and channel, which knowledge-base commit and release, when, and the commands |
| `recording.json` | for each body: the request that was sent, the status and the content type that came back |
| the rest | the bodies |

| Set | The state it records |
|---|---|
| [`edge-empty`](edge-empty/NOTE.md) | a state root that was only just created: nothing synced, no run. Also every refusal |
| [`edge-synced`](edge-synced/NOTE.md) | the knowledge base synced, no saved profile and no run: nothing ranks yet |
| [`edge-planned`](edge-planned/NOTE.md) | a saved profile, eight runs made by `fire plan` with their reviews, and the catalogue judged for each of the five intents |
| [`edge-live`](edge-live/NOTE.md) | the stream, while a plan is made in another process |
| [`edge-stopped`](edge-stopped/NOTE.md) | the development server running and Fire stopped |
| [`beta-empty`](beta-empty/NOTE.md) | a Fire built for the `beta` channel, on a new state root |
| [`m5-rerun`](m5-rerun/NOTE.md) | what the Fire of milestone 5 answered the `setup-rerun` flow: an older Fire, which serves none of the dashboard's own parts and whose benchmark has no figure for generation |

The state root of a recording is a folder under `apps/web/.state/`, which Git ignores: one document, the
hardware class, carries the path of the saved machine profile, which would say where on somebody's machine it was
recorded. The recorder writes a neutral path in its place, and a test fails if a recording ever holds a real one.

To record a set again, start the pair as its note says and run
`pnpm record --set <name> --through <the development server's port> [--fire <Fire's port>] [--what …]`.
The recorder holds no token and never calls a route that returns one. It removes what the set's folder held first,
all but the note, which whoever recorded brings up to date. A test that cannot find a recording fails; it does not
skip.

## The sets that are flows, and the gate that holds them (spec F20, D-F20-49)

Nine sets — the five of a whole setup and four of the dashboard's, below — are each one flow of `scripts/flows.ts`.
They are recorded by one command, which starts each root's pair as the set's note says, runs the flow through the
recorder and answers its pauses:

```text
pnpm --filter ever-fire-e2e record --out ../web/fixtures [--only <set>,<set>] [--jobs <n>]
```

The pipeline records the same nine sets on every change, into a scratch folder, and holds each to the committed set
of its name in a normal form (`apps/e2e/drift/`): the exchanges in order, each JSON body's outline and the
contract's words in it, the stream's events and each run's states. When that gate names a set, either Fire is right
— record the set again with the command above, bring its note up to date and commit it with the change that moved
it — or the change broke the contract. What a recording holds of the instant it was made, and what depends on the
machine that recorded, is not compared; spec F20's D-F20-54 and `apps/e2e/drift/machine-dependent.json` say what.
Whether the benchmark's requirement held is the recording runner's load: what follows from it is compared where the
two recordings measured the same outcome, and left out where they did not (D-F20-57).
The other sets are states of other builds and roots, recorded by resource; they are not recorded again by the gate.

## The sets of a whole setup (spec F13, D-F13-52)

Five more sets are recorded from F12's path test on the stand-in: a `fire serve` with a release
trusted for development, `--artifact-source` and `--os-standin`, and this application's development server in
front of it. Each is one flow of `scripts/flows.ts`, which the command above records; by hand, with the pair
started as the set's note says, it is

```text
pnpm record --flow <setup-first-run|setup-elevated|setup-refusals|setup-undo|setup-rerun> --through <the development server's port>
```

A flow records every read and every command in order — a command's body in `<name>.body.json` beside its answer,
and its headers but never `Authorization` — and the stream throughout, in `events.txt`, with `stream.marks` saying
how many commands had been sent when each piece arrived, which is when the replay hands it to the page
(`src/test/replay.ts`). Every flow but the first begins with what the page reads beside the status on a load
(`load.*`), so that the page can be replayed where the set begins. A step that needs something outside the page — a
profile swapped in, a second Fire command holding the lock, the stand-in's helper told to approve or decline — is a
pause that says what to do; two commands that have to meet — a second sync while the first runs — are sent at once
(`together`) and recorded as the one Fire accepted, then the one it refused; a restart is the server's own (`POST …/restart`, which the stand-in's helper carries out
as a new boot). One field is replaced, and only one: the text of a key made while recording becomes `fire_key_` and
64 zeros, and `recording.json` names the replacement under `replaced`. Until a set is recorded it is listed as owed
in `src/setup/flows.test.tsx`; all five are recorded.

| Set | The state it records |
|---|---|
| [`setup-first-run`](setup-first-run/NOTE.md) | a new root set up to the point of planning |
| [`setup-elevated`](setup-elevated/NOTE.md) | a plan at S4 with an administrator's step and a restart, carried out to `DONE`, and a key |
| [`setup-refusals`](setup-refusals/NOTE.md) | the lock held by another command, an approval refused four ways, a second operation, a run cancelled while carried, a prompt declined |
| [`setup-undo`](setup-undo/NOTE.md) | the root `setup-elevated` leaves, undone keeping the models and then removing them |
| [`setup-rerun`](setup-rerun/NOTE.md) | a root set up, another machine swapped in, `rerun`, and the plan made again for it |

## The dashboard's sets (spec F14, D-F14-23)

Recorded the same way, from the same fixture with the stand-in generating (`FIRE_RECORD_GENERATES=1`), each one flow
of `scripts/flows.ts`, in this order on one new root. Each begins with the setup view's reads on a load (`load.*`) and
the dashboard's (`board.*`, each where the status names its feature).

| Set | The state it records |
|---|---|
| [`dash-served`](dash-served/NOTE.md) | a configuration served by the stand-in: every document the dashboard reads, an engine instance stopped, started and restarted, a model unloaded and loaded, a key made and revoked |
| [`dash-settings`](dash-settings/NOTE.md) | the settings changed and back, Fire's update checked, sharing turned off and on with the preview at each, a send asked for, the receipts |
| [`dash-usage`](dash-usage/NOTE.md) | usage after requests sent through the endpoint without a key, and each series of the machine, its graphics processor and the model for fifteen minutes, a day and thirty days |
| [`dash-stream`](dash-stream/NOTE.md) | one whole stream of a served configuration left alone, from `hello` to the end of its lifetime: its samples, and what else Fire said meanwhile |
| [`dash-refusals`](dash-refusals/NOTE.md) | a write refused for `conflict`, `not_found` and `bad_request`, as Fire answers them, and a route no Fire serves |

`dash-measured` and `dash-gpu` are not recorded yet.

