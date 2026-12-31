---
title: "The model endpoint"
description: "How a program on this machine talks to the models Fire set up: one address, a key of its own, a route for each kind of model, and what each answer means when no engine can serve."
sidebar_position: 11
---

Fire puts **one address** in front of whatever engine it set up, so that a program asks Fire and never has to
know which engine answers, where it listens, or whether it was restarted a minute ago.

> **Where this stands.** `fire serve` serves the endpoint, and starts the engines that are set up when it
> starts. [`fire setup`](/cli#fire-setup) sets models up, and [`fire keys`](/cli#fire-keys) makes, lists and
> revokes keys; so does **Make a key** in the [setup view](/setup-view) and on the [dashboard](/dashboard).
>
> This has been proven on one kind of machine only: Windows on x86-64, on the processor. There a setup of five
> kinds of model — text, embeddings, speech to text, text to speech and images — reached its end with real
> engines, and this endpoint answered each of them. On a graphics card, on Linux and on macOS it has not run on a
> real machine yet. Video jobs and realtime sessions have been answered only by a stand-in for the engine.

## What `fire serve` starts

When the server starts it reads what is set up and starts the engine for each model that is kept loaded: it
waits until the engine is ready, asks it one small question to prove it answers, and checks that it listens on
this machine only. Then it prints its first line, which ends with what the endpoint serves:

```text
…; the model endpoint at http://127.0.0.1:3473/v1 serves model.one
…; the model endpoint at http://127.0.0.1:3473/v1 serves model.one; loads model.two and model.three when a request first asks for each
…; the model endpoint at http://127.0.0.1:3473/v1 does not serve model.one (EXITED_BEFORE_READY)
…; the model endpoint at http://127.0.0.1:3473/v1 has no model set up and says so to every request
```

A model [loaded on demand](#models-loaded-on-demand) is not started with the server: the line says that a
request loads it. (A setup made before models were loaded on demand gives no memory to load one in; there the
line says the model is not served, and why.) An engine that fails to start does not stop the server: the line
says which model is not served and why, and the endpoint answers for it as the table below says. An engine that was serving and ends by itself is started
again, a limited number of times; after that the answer is `DEGRADED` until you restart the server.

The engine belongs to the server. When you stop the server — Ctrl-C, a termination signal, closing its
console — it asks the engine to stop, waits the time the engine is allowed, and makes certain it has ended
before it exits. If the server's process is ended without being asked, the engine still ends with it: on
Windows and Linux at once; on macOS at the next Fire command, which finds it and ends it.

During tuning, Fire waits for the previous engine to finish before starting its replacement.
On Windows it allows up to 30 seconds after a forced stop for the whole process group to exit.
If that wait expires, the engine still shows as `stopping` until Fire confirms the exit. A later
stop or restart can finish the pending stop. Fire keeps counting the engine's memory until then.

What is serving is in `GET /fire/v1/status` of [the local API](local-api.md) (`endpoint.models`, with a reason
for each model that is not), and `GET /ready` — no token needed — is `200` when every model that is kept
loaded is served.

While a server has an engine it holds the state root's lock, so a command that changes the state root is
refused with `state_locked` until the server ends. A server with nothing set up holds no lock.

## The address

The endpoint is on the same port as [the local API](local-api.md), under `/v1`:

```
http://127.0.0.1:3473/v1
```

That is the address to give a program that asks for an API base address. It is on the loopback address only:
Fire does not listen on the network, so another machine cannot reach it directly.

**An engine has a port of its own, and it is not for you.** Fire chooses it anew at every start, keeps it out
of every answer, and gives the engine a secret of its own that only Fire presents. A program that talked to
the engine directly would lose its address at the next restart and would be talking to a server with no check
in front of it.

## A key

Every request needs a **key**, from this machine too, unless you let programs on this machine go without one
([below](#a-program-on-this-machine-without-a-key)). A key opens the model endpoint and nothing else: it
cannot change a setting, start a setup, or read anything from the local API. The reverse holds as well — the
admin token of the local API does not open the model endpoint — so the token you paste into a chat program's
settings can ask a model a question and do nothing more.

A key is `fire_key_` followed by 64 characters. It is shown **once**, when it is made; Fire keeps only a digest
of it and cannot show it again. A key that is revoked stops working at once.

Send it as a bearer token:

```
Authorization: Bearer fire_key_…
```

### A program on this machine without a key

The setting `keyless_loopback` lets a program on this machine call the endpoint with no key. It is off until you
turn it on: with the switch on the dashboard's **Connect** page, or with `POST /fire/v1/settings` of
[the local API](local-api.md). Fire reads it at every request, so it applies at once.

With it on, a request goes without a key when it comes from the loopback address and carries no `Authorization`,
no `Origin` and no `Sec-Fetch-Site` header. A browser always sends one of the last two, so a web page is still
asked for a key. A request that does send a key is checked as before: a wrong key is refused.

## The routes

Each route belongs to one kind of model — its slot — and is served for a model of that slot whose engine
serves it.

| Route | Body | Served for a model of |
|---|---|---|
| `POST /v1/chat/completions` | JSON | `text` |
| `POST /v1/completions` | JSON | `text` |
| `POST /v1/responses` | JSON | `text` |
| `POST /v1/messages` | JSON | `text` |
| `POST /v1/embeddings` | JSON | `embeddings` |
| `POST /v1/rerank` | JSON | `rerank` |
| `POST /v1/audio/transcriptions` | a form | `stt` |
| `POST /v1/audio/translations` | a form | `stt` |
| `POST /v1/audio/speech` | JSON | `tts` |
| `POST /v1/images/generations` | JSON | `image` |
| `POST /v1/images/edits` | a form | `image` |
| `POST /v1/videos`, `GET /v1/videos/{id}`, `GET /v1/videos/{id}/content`, `DELETE /v1/videos/{id}` | JSON; none | `video`, as a job (below) |
| `GET /v1/realtime?model=…` | a WebSocket | `realtime`, as a session (below) |
| `GET /v1/models` | none | every model that is set up, each with its state and what it serves |

Each model in `GET /v1/models` carries Fire's own part, under `fire`: its `slot`; its `state`; the `routes` it
serves here, by name (`chat`, `embeddings`, `audio_transcriptions`, …); its `residency`, `resident` or
`on_demand`; the `context` its engine was started with, in tokens, where its slot has one; and `sequences`, how
many requests its engine serves at once.

The `model` in a request is the model's id as `GET /v1/models` lists it. There is no default model and no
matching by part of a name. A model of another slot does not serve a route — a speech model is not asked for a
chat answer — and the answer says so: `MODEL_DOES_NOT_SERVE_ROUTE`. `responses` and `messages` are served for
an engine that speaks them; Fire does not turn one of these shapes into another.

Fire reads three things from a request — which model, whether the answer is to be a stream, and on the image
and audio routes the format asked for — and changes nothing: the engine gets the bytes you sent, and you get
the bytes the engine sent, audio and images included. A route that takes a **form** (`multipart/form-data`) is
read for its fields `model`, `stream` and `response_format`, wherever they are among its parts; a file in the
form is never opened and reaches the engine as you sent it. An image is answered as bytes or as `b64_json`,
never as an address: `response_format: url` is refused. A header on every answer says who wrote it:

| `Fire-Source` | Meaning |
|---|---|
| `engine` | the engine's own answer, forwarded as it was — a refusal of the engine's included |
| `router` | Fire's own answer: the list of models, or one of the answers below |

If a request is longer than the model's context, the engine says so and you get its answer. Fire does not
count tokens itself, and reads the engine's own counts only from an answer that is JSON or a stream of events.

## When no engine can serve

Fire answers at once, in one document, and says which of the reasons it is. It never leaves you with a refused
connection or half an answer.

```json
{ "error": { "code": "engine_unavailable", "exit_code": 51, "reason": "STARTING",
             "message": "The engine for this model is starting. Ask again shortly.",
             "type": "service_unavailable_error", "param": null } }
```

| Status | `reason` | What it means | What to do |
|---|---|---|---|
| 401 | — | no key, a wrong key, a revoked key, or a token of the local API | send a key |
| 400 | `LENGTH_REQUIRED` | the request states no `Content-Length` | send one; a chunked request is not read |
| 413 | `BODY_TOO_LARGE` | the body is longer than Fire reads: 8 MiB for JSON, 64 MiB for a form | send less |
| 415 | `MEDIA_TYPE_NOT_ALLOWED` | the route reads a form, and the body is not `multipart/form-data` with a boundary | send a form |
| 400 | `MULTIPART_INVALID` | the form cannot be read within Fire's bounds: more than 32 parts, a part's headers over 8 KiB, a field over 64 KiB, a field stated twice, no closing boundary | — |
| 415 | `MEDIA_FORMAT_NOT_SUPPORTED` | the file is in a format Fire cannot convert for this engine (AAC, M4A, Opus, …) | send WAV, FLAC, MP3 or Ogg Vorbis; PNG, JPEG, WebP, GIF or BMP |
| 413 | `MEDIA_TOO_LARGE` | the recording is longer than 30 minutes, or the image larger than 8,192 × 8,192 pixels | send less |
| 400 | `MEDIA_NOT_DECODABLE` | the file is not what its own header says | — |
| 404 | `JOB_NOT_FOUND` | no job of that id for this key | — |
| 503 | `TOO_MANY_SESSIONS` | the realtime model holds as many sessions as it can | wait; `Retry-After` |
| 409 | `JOB_NOT_DONE` | the job has no content yet, or ended without one | follow its document |
| 400 | `FIELD_NOT_SUPPORTED` | the request asks for something Fire does not offer on this route; `param` names the field (`response_format: url` on an image route) | ask for `b64_json` |
| 400 | `BODY_NOT_JSON` | the body is not a JSON object | — (one UTF-8 byte order mark before it, as Windows PowerShell pipes one, is skipped, and the engine is sent the body without it) |
| 400 | `MODEL_MISSING` | the body, or the form, names no model | name one |
| 404 | `MODEL_NOT_CONFIGURED` | the model named is not set up here | ask `GET /v1/models` what is |
| 404 | `MODEL_DOES_NOT_SERVE_ROUTE` | the model is set up, and is of another kind, or its engine does not serve this route | ask `GET /v1/models` which routes it serves |
| 404 | `ROUTE_NOT_SERVED` | the path is not served | — |
| 503 | `NOT_CONFIGURED` | nothing is set up yet | run the setup |
| 503 | `STARTING` | the engine is loading | wait; the answer has a `Retry-After` |
| 503 | `RESTARTING` | the engine ended and is being started again | wait; `Retry-After` |
| 503 | `NOT_RUNNING` | the engine is not running and will not start by itself | look at it: `fire status` |
| 503 | `DEGRADED` | the engine ended too often and is not started again | look at its log |
| 503 | `QUEUE_FULL` | the engine is busy and no more requests can wait | wait; `Retry-After` |
| 502 | `UPSTREAM_CLOSED` | the engine closed the request before it answered | look at its log |
| 504 | `UPSTREAM_TIMEOUT` | the engine did not begin to answer in ten minutes | — |
| 502 | `UPSTREAM_INVALID` | the engine's answer is not in the shape its release says, so the format you asked for cannot be built from it | — |
| 503 | `ADAPTER_NOT_BUILT`, `ADAPTER_CONFLICT`, `ADAPTER_INVALID` | this build cannot ask this engine as its release says | update Fire or the knowledge base |
| 503 | `LOADING` | a model loaded on demand did not finish loading in ten minutes; its load goes on | ask again; `Retry-After` |
| 503 | `LOAD_FAILED` | a model loaded on demand could not be started | look at it: `fire status` names the start's own code |
| 503 | `NO_ROOM` | the model cannot be loaded now: what would have to be unloaded for it is busy | wait; `Retry-After` |
| 503 | `MEMORY_NOT_AVAILABLE` | the model cannot be loaded even with every idle model unloaded, or the setup was made before models were loaded on demand | run the setup again |

`GET /v1/models` answers in every one of these states: an empty list when nothing is set up, and otherwise
each model as `ready`, `starting`, `cold` or `unavailable`.

## Models loaded on demand

When you set up just one model, Fire keeps it loaded through benchmarking and verification.
For example, a speech-only setup starts its model with `fire serve`. The same speech model
can load on demand when you set it up alongside other models.

A setup can keep a model loaded — started with `fire serve` and never let go — or load it **on demand**. A
model loaded on demand is listed as `cold` until a request asks for it; that request waits while the model
loads (up to ten minutes; a processor alone can take minutes for a large model) and is then answered as any
other. One model is loaded at a time. To make room, Fire unloads the models loaded on demand that are idle,
the one used longest ago first — never a model kept loaded, one that is answering, or one that is loading. A
model idle for longer than the setup says is unloaded on its own, and the next request loads it again. Memory
is counted against what the setup's plan may use on each device, and counted as given back only when the
system says it is. `fire status` shows each model's state, what each device holds and why a model was last
unloaded (idle, room or by hand); `GET /fire/v1/residency` says it under each instance's `unloaded`, with when,
and for room the model whose load needed it. `fire models load` and `fire models unload` move a model by hand.

## Recordings and images

Some engines read only one kind of file — a speech engine that reads 16 kHz WAV, an image engine that reads
PNG. For such an engine Fire converts the file in your form before the engine gets it, and you may send any of
the formats below. Nothing else of the form changes, and the converted copy is kept in memory for the length of
the request only.

| Converted for the engine | Formats read |
|---|---|
| a recording, to WAV at 16 kHz, one channel, 16-bit | WAV (integer or float samples), FLAC, MP3, Ogg Vorbis |
| an image, to PNG with alpha | PNG, JPEG, WebP, GIF (its first frame), BMP |

AAC, M4A, Opus and audio in a video file are not read: Fire has no decoder for them under a licence it can ship,
and answers `MEDIA_FORMAT_NOT_SUPPORTED` — convert such a file to one of the formats above first. A file is
judged by its own bytes, not its name. A recording longer than 30 minutes, or an image larger than
8,192 × 8,192 pixels, is `MEDIA_TOO_LARGE`, judged from the file's header before it is decoded; a file that is
not what its header says is `MEDIA_NOT_DECODABLE`. For an engine that reads your file as it is, Fire sends it as
it is and the engine says what it can read.

Where an engine answers a transcription in one format only, Fire builds the format you ask for —
`response_format` `text`, `srt`, `vtt` or `verbose_json` — from the engine's text and timed segments, and an
engine that answers an image with its bytes is answered to you as `b64_json`. Fire adds no figure the engine did
not state: no token count, no language, no length it did not give.

## Video: a job you follow

If the engine uses a workflow, Fire starts each job with a fresh copy from the verified release.
Send the inputs the model accepts, such as a prompt or seed. Fire fills only the inputs the adapter
maps. Omitted values keep their defaults. A mapped object or array gets `400` / `FIELD_NOT_SUPPORTED`.
If the workflow is missing, invalid or from a different release, Fire returns `503` / `ADAPTER_INVALID`
before it queues a job.

A video takes longer than a request should wait, so `POST /v1/videos` is answered at once with a **job**:

```json
{ "id": "job_01JD…", "object": "video", "model": "model.…", "status": "queued", "created_at": 1763370000 }
```

Follow it with `GET /v1/videos/{id}`: its `status` goes from `queued` to `running` to `done`, or to `failed` with an
`error` that says why (`ENGINE_FAILED`, `JOB_TIMEOUT`, `OUTPUT_TOO_LARGE`, `UPSTREAM_INVALID` when the engine's
answer is not what its release says, `ENGINE_RESTARTED` when the server stopped while it ran).
Some engines name the output in the completed job's status. If the name is missing or is not a
single usable filename, the job fails with `RESULT_NAME_REFUSED`. Fire does not fetch the file.
If the engine identifies the job in each status reply, its adapter can require a match.
A missing or different ID then fails the job with `UPSTREAM_INVALID` before Fire fetches anything.
This check is required when the engine takes the filename as a query parameter.
Some engines report cancellation separately. When the adapter describes this state,
Fire reports `cancelled` with error `CANCELLED` and stops polling. The owner can still read
the job until it expires or is deleted. There is no video to download.
Use the job ID to read its content. The engine's filename stays private.

Once it is `done`, `GET /v1/videos/{id}/content` is the video itself; before, the answer is
`409` / `JOB_NOT_DONE` with a `Retry-After`. `DELETE /v1/videos/{id}` stops a job that runs and removes it.

A job is the key's that made it: any other key gets `404` / `JOB_NOT_FOUND`, the same answer as for an id that was
never made. Fire keeps no word of what you asked — only the job's state and its output, readable by its owner on
this machine — and removes a job 24 hours after it ended, or when you delete it.

## Realtime: a WebSocket session

`GET /v1/realtime?model=<id>` with a WebSocket opening (`Upgrade: websocket`, version 13) and your key in the
`Authorization` header — never in the address — becomes a session with the model's engine: Fire opens the
engine's side first and answers `101` only once it is open. Frames then cross as they are sent, both ways; Fire
reads each frame's header and nothing of what it carries. No extension is negotiated: a compression you offer is
not used. The model is the address's one parameter; any other is refused. The sub-protocols you offer are passed
to the engine, so a key among them is refused like a key in the address (`400` / `CREDENTIAL_IN_URL`), before
anything is opened: treat that key as exposed.

Fire ends a session itself only with a close frame that says why: `1001` after five minutes with no frame either
way, or after an hour; `1009` for a frame larger than 16 MiB, of which nothing is passed on; `1011` when the engine
went away. If the engine stopped in the middle of a frame, Fire cannot add a close after it, and only drops the
connection. An engine holds as
many sessions at once as its release says; one more is `503` / `TOO_MANY_SESSIONS` with a `Retry-After`. A page
of another origin is refused, as everywhere on this address.

## Streams

A request with `"stream": true` is relayed as the engine sends it, piece by piece. If you close the connection,
Fire closes its request to the engine at once, which frees the engine for the next request. If the engine
stops in the middle of a stream, Fire sends one last event that holds its error document and then closes —
**without** the engine's own final event, so a cut answer cannot be mistaken for a whole one.

## How many requests at once

An engine is started to serve the number of requests at once that its plan states — its `sequences` in
`GET /v1/models` — and Fire lets that many through. With the knowledge base as it is today, a text model planned
for chat serves one, and one planned for coding or for an agent serves two (see
[`fire plan --workload`](/cli#fire-plan)). The routes of one engine share that number: a chat
request and a completion to the same engine count alike. Up to 16 more wait their turn, each up to a minute;
beyond that the answer is `QUEUE_FULL` with a `Retry-After`. This is what keeps the speed you see the speed the
plan promised.

## What Fire keeps

For each request Fire keeps a **timing**: which route, which model, the status, how long it waited and took,
how many bytes went each way, and the token counts the engine itself reported. It keeps **no word** of what
was asked or answered, no header and no address. Each timing is kept in memory only, the newest ones, while the
server runs.

What is written to disk is a sum for each minute: for each model, how many requests there were by the kind of
answer, the token counts the engines stated, and how long requests waited and how long the engine took to its
first byte, counted in ranges. It goes into
`telemetry/minutes/` in the state root, is kept 30 days unless the settings say otherwise, and never leaves the
machine. The dashboard's **Usage** page draws it. See [State on disk](/state-on-disk).
