10WH (10x Win Hunt)

## Description

When an album syncs for the first time, the app downloads its file list in pages of up to 2,500 files (about 3 MB). Over HTTP/2 such a page arrives at no more than 64 KB per round trip, however fast the connection is. At 100 ms to the server a page takes 5 s, and a 10,000-file album 23 s. This affects anyone who logs in on a new phone, reinstalls, or is given a large shared album, and it gets worse with distance to the server.

**Cause:** `package:http2` starts every connection with a 64 KB receive window (`lib/src/flowcontrol/window.dart`), has no setting for it, and shares it between all requests to the host. `NetworkClient` sends all https API calls that way (`lib/core/network/network.dart`). It also never asks for gzip, although museum offers it (`server/cmd/museum/main.go:595`).

**Fix:** requests that are likely to be large now use the HTTP/1.1 adapter that is already in the app as a fallback and for some requests with a body. It has no such limit, and asks for gzip. These are:

- an album's first diff, and the pages after one that said there is more (`collections_gateway.dart`)
- the diff of a public album (`collection_share_gateway.dart`)

Everything else stays on the shared HTTP/2 connection. Sending *all* diffs over HTTP/1.1 would make a routine sync slower (see below).

### Please check first: does production speak HTTP/2 to the app?

The nginx config in this repo has it on (`server/scripts/deploy/museum.nginx.conf:15`), but I did not contact production. If it does not, the app already uses the fast path and this PR changes nothing. To check:

- `curl -sI --http2 -o /dev/null -w '%{http_version}\n' https://<api host>/ping` prints `2`, or
- the app log does **not** contain "using IO adapter for this app session" for the API host.

### Results

Release-mode (AOT) build on Linux against a local server that simulates delay and bandwidth. Median of at least 5 runs unless noted, order of old and new swapped, in ms.

**Whole sync of a 10,000-file album** (download, parse, decrypt, store):

| Round trip | 50 Mbit/s | | 10 Mbit/s | |
|---|---|---|---|---|
| 20 ms | 8,300 -> 4,143 | 2.0x | 12,845 -> 8,162 | 1.6x |
| 100 ms | 23,010 -> 4,950 | **4.6x** | 25,205 -> 8,945 | 2.8x |
| 300 ms | 61,088 -> 7,433 | **8.2x** | 63,322 -> 10,915 | 5.8x |

**One page of 2,500 files.** This is where the 10x is, but only for pages after the first. The first page also opens the HTTP/1.1 connection:

| Round trip | 50 Mbit/s, first page | 50 Mbit/s, next page | 10 Mbit/s, first page | 10 Mbit/s, next page |
|---|---|---|---|---|
| 20 ms | 1,363 -> 430 (3.2x) | 1,457 -> 314 (4.6x) | 2,594 -> 1,414 (1.8x) | 2,552 -> 1,357 (1.9x) |
| 100 ms | 5,196 -> 1,054 (4.9x) | 5,070 -> 418 (12x) | 5,750 -> 1,904 (3.0x) | 5,586 -> 1,427 (3.9x) |
| 300 ms | 14,999 -> 2,851 (5.3x) | 14,503 -> 652 (22x) | 15,537 -> 3,412 (4.6x) | 15,052 -> 1,727 (8.7x) |

At 100 ms and 50 Mbit/s, waiting for pages was about 90% of the old sync and is about half of the new one. The rest is decrypting and storing, which this PR does not touch. Server query time and thumbnails are not included, so the gain a user sees is somewhat smaller.

**Other conditions** (100 ms, 50 Mbit/s):

| | Before | After |
|---|---|---|
| 87,000 files in 61 albums (2 runs) | 213 s | 44 s |
| 10,000 files, mid-range phone (simulated) | 27.1 s | 6.3 s |
| 10,000 files, older phone (simulated, 3 runs) | 30.0 s | 9.3 s |
| Next page, server without gzip | 5,093 ms | 625 ms |
| Connection lost during page 2, then retried (1 run) | 8.2 s + 17.5 s | 1.8 s + 3.9 s |
| 6 full pages at once, peak memory (1 run) | 467 MB | 456 MB |
| Downloaded for 10,000 files | 12.4 MB | 6.5 MB |

After a lost connection both versions keep the finished page and continue from there. The resulting database is identical in every run (hash over all columns except the local row ID).

On the simulated phones the sync causes about 70% fewer missed frames in total (older phone: 523 -> 161), because it is over sooner. On the older phone the longest single stall was higher in 2 of 3 runs, though: about 175 ms, where the old code stayed at or below 123 ms. The mid-range phone showed no such difference (at most 71 ms, before 113 ms).

**Small syncs, five requests in a row:**

| | 100 ms | 300 ms |
|---|---|---|
| Routine sync, 5 changed files each | 516 -> 515 | 1,516 -> 1,515 |
| Routine sync, 50 changed files each | 897 -> 894 | 2,297 -> 2,295 |
| Five new albums of 50 files | 896 -> 849 | 2,300 -> 2,449 |
| *Not done: all diffs over HTTP/1.1, 5 changed files each* | *724* | *2,122* |

**What gets slower:** the first diff of an album with fewer than about 200 files, when no HTTP/1.1 connection is open yet. It costs one extra round trip (two for a nearly empty album) for the new connection: 50 files take 412 instead of 312 ms at 100 ms, and 1,213 instead of 912 ms at 300 ms. Albums that follow within 3 s reuse the connection. From about 300 files it is faster: 1,000 files take 854 instead of 2,210 ms (at 100 ms).

### Behaviour for callers

I compared both paths on JSON with and without gzip, empty bodies, 204, 401, 404, 429, 502 with HTML, redirects (same host, other port), cancelling, timeouts, lost connections, refused connections, an untrusted certificate, a server without HTTP/2, and a self-hosted server over http. Data, status codes, error types and the sent login headers are the same. Differences:

- Response headers now also contain `content-encoding` and similar, and `content-length` is the compressed size. No caller of these requests reads them.
- When a server accepts the connection but never answers, the timeout is now the connect timeout instead of the separate TLS one. Both are 15 s in the app.

### Risk: low

Few lines, and the HTTP/1.1 adapter is already used in the app. On the server this means one more connection per syncing client, and gzip work for these pages (31 ms for a 3 MB page on the test machine), as web and desktop clients already cause.

### Not covered

- The first page of a *large* change to an album that was synced before, for example after adding thousands of files on another device, still uses HTTP/2. The request does not show that it will be large. The pages after it are fast.
- Trash, file data and people lists can also be large (up to 3.4 MB for a trash page). I left them alone: for accounts with nothing there, every routine sync looks like a first one and would pay for the extra connection.

### Not tested

No phone, no iOS or Android run. The test machine is x86 Linux; phones are simulated by slowing down one CPU core. The network and server are simulated, so nginx, museum's database time and packet loss are missing. To save time, most old runs shared two CPU cores with other runs. They mostly wait for the network, and the cases I also ran alone gave the same times. The old 87,000-file runs were split into five parts whose times are added up.

## Tests

- New `test/gateways/collections_gateway_test.dart` with a real TLS server that speaks HTTP/2 and HTTP/1.1: all pages of a first diff and public albums avoid HTTP/2, small diffs stay on it, and errors (401, 502 with HTML, connection lost halfway) look the same to callers. All four fail without the change in `network.dart`.
- `flutter test` for gateways, sync, collections, upload/download modules and core: all 213 pass.
- `flutter analyze` on `lib` and the new test: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
