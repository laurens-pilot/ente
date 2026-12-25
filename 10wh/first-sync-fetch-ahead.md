10WH (10x Win Hunt)

## Description

After signing in on a new device, the app lists every album's files from the server. It asked for one album at a time and waited for each answer before asking for the next (`remote_sync_service.dart`, `_syncUpdatedCollections`). Every album therefore cost at least one round trip. This is slowest for people with many albums on a slow connection.

Now the next albums' pages are requested while the current one is being stored, up to 6 at a time. Albums are still stored one by one, in the same order.

- The first page is requested alone, so the first photos show up as early as before.
- If uploaded files change on this device during the sync (deleted, moved, edited, album removed), pages that were requested earlier are thrown away and requested again. Otherwise an old page could bring back a deleted photo.
- If a connection drops, the diff request is retried at most twice, after 0.5 s and 1 s. Server errors (4xx, 5xx) are not retried. Before, one dropped connection ended the sync until the next trigger.

Time for the whole remote sync, over HTTP/2 with TLS:

| Account | Round trip | Before | After | Runs each |
|---|---|---|---|---|
| 1,000 files, 10 albums | 100 ms | 3.9 s | 3.1 s | 3, median |
| 10,000 files, 60 albums | 100 ms | 29.4 s | 22.5 s | 3, median |
| same, simulated slow phone | 100 ms | 27.9 s | 23.8 s | 2, average |
| same, 5 Mbit/s | 50 ms | 25.4 s | 20.0 s | 1 |
| same, every 10th diff request dropped | 20 ms | 18.6 s | 9.7 s | 1 |
| 10,000 files, 10 albums | 300 ms | 61 s | 57 s | 1 |
| 10,000 files, 300 albums | 300 ms | 122 s | 59 s | 1 |
| 10,000 files, 1,000 albums | 300 ms | 336 s | 80 s | 1 |
| 87,000 files, 1,000 albums | 300 ms | 738 s | 486 s | 1 |
| 200,000 files, 60 albums | 20 ms | 151 s | 118 s | 1 |

**The gain depends on the number of albums.** With 10 to 60 albums it is about 7-23% at these round trips. It is 2-4x only with hundreds of small albums. We have no data on how many albums real accounts have, so 1,000 should not be read as typical. With large albums the limit is the 64 KB per round trip that the HTTP/2 client can receive, which this PR does not change.

The table covers the listing of files. Signing in and downloading thumbnails are separate and unchanged.

### Risks

- Pages waiting to be stored take memory: peak went from 481 to 516 MB with 200,000 files, and from about 420 to 437 MB with 10,000.
- With few large albums, the middle of the sync can look slower because requests share the connection: in the 10-album case half the photos were in after 45 s instead of 32 s. The total was still shorter.
- With no connection at all, an attempt can take up to about 46 s to fail instead of 15 s, because of the retries.
- After a server error or a local change, up to 5 pages may be requested again. When nothing fails, the number of requests is the same as before.
- New code that changes uploaded files locally without sending a files-updated event must call `discardPagesFetchedAhead()`.

## Tests

- New `remote_sync_diff_test.dart` (16 tests): order of events, one request per page, files deleted or restored during a sync, album removed during a sync, another sync of the same album, logout, 404 and 500 in the middle, dropped connections, retry limits. I removed each safeguard in turn and at least one test failed each time.
- The existing `remote_sync_service_test.dart` passes. `flutter analyze` reports no issues on the touched files, and they are formatted.
- Before and after gave the same database rows, sync times and events in the same order, for first syncs and for a later sync with edits and deletions, including shared albums. In the runs with a server error, a dropped connection or an 8 s outage, the final rows and sync times were also the same.

**Not tested**

- No phone, no iOS or Android run. Measured with profile builds on x86 Linux with generated accounts, a local test server, a simulated network and, in one row, a simulated slow phone.
- No request was made to the real server. The effect of more parallel requests on it was not measured.
- Except for the slow phone row, runs shared the machine with other work, so small differences are not meaningful. Rows with 1 run show no spread.
- The before and after runs at 300 ms were not made back to back.
- Not measured: 20 Mbit/s, slower phones than the one simulated, and a slow phone with a very large account.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
