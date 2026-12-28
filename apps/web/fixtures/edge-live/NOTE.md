# `edge-live` — the stream, while a plan is made in another process

| | |
|---|---|
| Fire | commit `c84cc468b405`, version 0.1.0, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 53, channel `edge`, compiled from `ever-co/fire-kb` at `2c425fe8decb` (`develop`), development trust |
| Recorded | 2026-11-14 (01:56 local), on Windows 10, through the development forwarder on port 34741, Fire on port 34731 |

The pair of [`edge-planned`](../edge-planned/NOTE.md), still running. The recorder held the stream open for
fourteen seconds; four seconds in, a plan was made in another terminal.

```text
pnpm record --set edge-live --through 34741 --what stream --stream-seconds 14 &
sleep 4
fire plan --intent faster --brain none --profile apps/web/.state/edge/machine/profile.json
```

What it shows: `events.txt` holds `hello`, then the eleven events of that one run in the order they were
published — nine `state_entered`, from `WELCOME` to `REVIEW`, one `candidate_chosen` for the text slot, and
`review_ready` with `complete: true`. Their `id` does not start at 1: the server counts from the moment it
started, and the runs of `edge-planned` came first. The run itself is not in `edge-planned`, which was
recorded before it was made.
