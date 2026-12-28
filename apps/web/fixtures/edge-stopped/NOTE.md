# `edge-stopped` — the development server running, Fire stopped

| | |
|---|---|
| Fire | not running: the Fire of `edge-live`, stopped for this recording |
| Recorded | 2026-11-14 (01:56 local), on Windows 10, through the development forwarder on port 34741 |

The pair of [`edge-live`](../edge-live/NOTE.md), a second after `fire serve` was ended.

```text
pnpm record --set edge-stopped --through 34741 --what stopped
```

What it shows: every address under `/fire/v1` answers `502` with the forwarder's own document,
`SERVER_NOT_REACHABLE` — not an error document of Fire's, because Fire did not speak. The stream's address
answers the same way.

In the first recording of this state (2026-11-13) Fire was then started again on the
same state root. The forwarder's next request was refused once (`401`: the new process does not know the old
session), a new session was opened, and the request was repeated and served. The server's own request log, as
it was written:

```text
fire: GET - 401 unauthorised
fire: POST /fire/v1/launch-tokens 201
fire: POST /fire/v1/sessions 201
fire: GET /fire/v1/status 200
```
