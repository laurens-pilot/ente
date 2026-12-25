10WH (10x Win Hunt)

## Description

In large libraries, everything that asks "which rows belong to this uploaded file?" reads the whole `files` table, because no index starts with `uploaded_file_id`. At 87,000 files one such question takes 10 to 70 ms, at 200,000 files 20 to 180 ms. Some flows ask it once per photo:

- Deleting your own photos while looking at them in someone else's album asks once per photo, one after the other, before the request is sent (`trash_sync_service.dart:119`).
- Every swipe in the photo viewer asks twice, to find out whether the photo is in a shared album and to load its likes and comments (`detail_page.dart:1112`, `file_social_overlay.dart:137`).
- People thumbnails, the memories strip and the one-time backfill of missing file sizes ask as well.

This adds an index on `uploaded_file_id` in `files_db.dart` and lets the lookups use it.

- **The index only covers uploaded rows.** Files that are not uploaded all share the value -1. With a plain index, SQLite also switched about a dozen unrelated queries to it, such as the one for files waiting to be uploaded. With the partial index those keep the plan they have today. In return, each lookup has to repeat the condition `uploaded_file_id != -1`.
- **Three lookups within one album** (`deleteFilesFromCollection`, `removeFromCollection`, `doesFileExistInCollection`) now use the existing `cid_uid` index in the same way.
- **The order is now explicit.** Rows used to come back in the order of the scan, and some callers depend on it: a delete request names the first own album in the list. The index alone would have changed which album that is, so the queries now say `ORDER BY` where a caller can see the order.

### Before and after

Median of at least five runs (three for the viewer, 50 or more swipes each), compiled Dart code (profile build) on an x86 Linux machine, SQLite 3.51.1 as shipped in the app. The server is a local one that answers after 200 ms.

| | Files | Before | After |
|---|---|---|---|
| Delete 100 own photos seen in someone else's album | 10,000 | 528 ms | 215 ms |
| | 87,000 | 7,270 ms | 218 ms |
| | 200,000 | 16,680 ms | 218 ms |
| Same, 20 photos | 87,000 | 1,626 ms | 207 ms |
| Same, 100 photos, 300 ms server | 87,000 | 7,760 ms | 318 ms |
| Same, 100 photos, connection drops: time until the error | 87,000 | 7,130 ms | 13 ms |
| Viewer: shared state, likes and comments ready after a swipe | 10,000 | 3.5 ms | 0.2 ms |
| | 87,000 | 73 ms | 0.2 ms |
| | 200,000 | 182 ms | 0.2 ms |
| Viewer: CPU time for 50 swipes | 87,000 | 7.1 s | under 0.1 s |
| People: 30 faces shown, crops already on disk | 87,000 | 171 ms | 27 ms |
| | 200,000 | 362 ms | 32 ms |
| Memories strip from its cache, 200 photos | 87,000 | 18 ms | 1.7 ms |
| Store the sizes of 1,000 files (blocks other writes meanwhile) | 87,000 | 8.4 s | 0.03 s |
| | 200,000 | 20.0 s | 0.01 s |

Slower phones, simulated by pausing the app on a single core (87,000 files, 3 runs or fewer each):

| | About 4x slower | | About 8x slower | |
|---|---|---|---|---|
| | Before | After | Before | After |
| Delete 20 own photos seen in someone else's album | 5.3 s | 0.2 s | 11.4 s | 0.3 s |
| People: 30 faces shown | 778 ms | 138 ms | 1,286 ms | 254 ms |
| Viewer: shared state, likes and comments ready | 340 ms | too short to simulate | not measured | not measured |

How much of each flow this is:

- **Deleting:** at 87,000 files the lookups are 7.1 of the 7.3 seconds. What remains is the request itself, so the loop stays as it is: 100 lookups now take 11 ms. Photos deleted from one of your own albums never needed the lookup and are not faster.
- **Viewer:** nearly all of the wait. This work does not run on the UI thread, so it is not a fix for dropped frames. It makes the like and comment state appear sooner and saves CPU time on every swipe.
- **People:** the lookup was about 140 of 171 ms.
- **1,000 files or fewer:** no visible difference.

### Costs and risks

- **Schema version goes from 37 to 38.** As with every earlier migration, an older app version refuses to open the database afterwards.
- **The first start after the update** builds the index: about 5 ms at 10,000 files, 25 ms at 87,000, 55 ms at 200,000, and about 0.2 s and 0.5 s at 200,000 files on the two simulated phones.
- **Writes:** replacing 2,500 rows takes 4 to 9 ms longer (110 to 115 ms at 87,000 files), adding 2,500 takes about 2 ms longer. 200 uploads finishing one by one and a first import of 87,000 local files are unchanged within noise. The database grows by 1.3 MB at 87,000 files (1.5%).
- **Very large lookups can get slower.** Asking for 5,000 files at once in a library of 10,000 takes 22 instead of 19 ms. If nothing is in memory yet, 1,000 scattered files at 87,000 take 40 instead of 26 ms, and 5,000 at 200,000 take 138 instead of 76 ms. With the table in memory the same lookups are faster (18 to 5 ms and 56 to 26 ms).
- **`ANALYZE`:** the app never runs it. If that changes, SQLite would pick the new index for a few other queries too, and at least one of them (`getHiddenFilesWithLocalCopy`) got up to 1.5 times slower that way.

## Tests

- New `files_db_uploaded_file_id_test.dart`: an existing database gets the index and keeps every row; every changed lookup finds its rows through an index; queries for files that are not uploaded do not use the new one; the order callers rely on.
- New `trash_sync_service_test.dart`: a photo in several own albums, added in mixed order, is deleted from the lowest one. It fails with the index alone.
- All 1,042 Photos tests pass. `dart format` and `flutter analyze` are clean.
- Compared old and new trash requests: identical for all 7,401 own photos at 10,000 files, and at 87,000 for all 7,581 that are in more than one album.
- Compared the plan and result of every query on `files` and `device_files` on eight kinds of library at 1,000, 10,000 and 87,000 files, including only local files, half local files and one album with 80% of all files. The rows are always the same. Without statistics, only the intended lookups change their plan. Timed all of them at 200,000 files as well, on a mixed and an only-local library: none got slower beyond noise. The very large lookups above are the exception, in smaller libraries.
- Killed the app 30 times around the migration at 200,000 files, three of them in the middle of building the index: the database always opened again with all rows, and the index was there after the next start.
- After a dropped connection nothing is deleted locally, and trying again works, as before.

Not tested: a real phone, iOS or Android. The slower phones are simulated by pausing the app most of the time on one core, which does not cover slow storage. Limited bandwidth was not simulated, because the delete request is only a few kilobytes.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
