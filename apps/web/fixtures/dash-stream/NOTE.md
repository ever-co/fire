# `dash-stream` — one whole stream of a served configuration, left alone

| | |
|---|---|
| Fire | commit `655c84a5a827`, with the dashboard's charts — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`, development trust (the recorder's fixture) |
| Recorded | 2026-11-18, 05:43Z → 05:58Z, on Windows 10, through the development forwarder, on the root `dash-refusals` left, with nothing else asked of Fire meanwhile |

How it was made: the pair as `dash-served`'s note says, `fire serve` started again on the same root, then

```text
pnpm --filter ever-fire-web record --set dash-stream --what stream --stream-seconds 960 --through 5291
```

What it shows: the status and the knowledge base as read before, and one stream from its `hello` (`lifetime_s:
900`, `heartbeat_s: 15`) to the end Fire gave it after fifteen minutes: 90 `sample` events about ten seconds apart,
4 `status` and 4 `services` events. The stream ended by itself before the recorder's sixteen minutes ran out.

What it is for: A-F14-14 — while the samples of a whole stream play, no page of the dashboard asks for anything
(`src/dashboard/stream.test.tsx`). An hour is four such lifetimes; a page reads its documents again once each time a
stream opens again (F13 D-F13-19), by design (F14 D-F14-39).
