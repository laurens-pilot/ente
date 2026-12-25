10WH (10x Win Hunt)

## Description

A local sync checks which photos on the phone changed since the last one. To do that it first read the local ID of every file in the library (`LocalSyncService.sync()`, `local_sync_service.dart:107`), usually to compare them with zero or one new photo. At 87,000 files that took about 146 ms, with pauses of about 30 ms on the UI thread.

It now asks the phone first and looks up only the files it returned, 500 at a time (`getExistingLocalFileIDsAmong`). The first import, which goes through the library year by year, still reads all IDs once.

This runs in the background: on every app resume, network change and change to the phone's photo library, after each photo saved from Ente to the phone, and in the background task.

**This step** (median; 10-15 runs on the Linux test machine, 5 on the phone settings, which vary a lot between runs; library fully on the phone and uploaded):

| Library, files found | Before | After | Longest UI pause |
|---|---|---|---|
| 1,000, none | 1.0 ms | 0.2 ms | 1 -> 1 ms |
| 10,000, none | 8.8 ms | 0.2 ms | 1 -> 1 ms |
| 87,000, none | 146 ms | 0.2 ms | 30 -> 1 ms |
| 87,000, 1 new | 157 ms | 2.1 ms | 22 -> 1 ms |
| 87,000, 500 new | 164 ms | 13 ms | 25 -> 1 ms |
| 87,000, 5,000 new | 271 ms | 118 ms | 33 -> 6 ms |
| 200,000, none | 339 ms | 0.2 ms | 57 -> 1 ms |
| 200,000, 1 new | 347 ms | 1.9 ms | 37 -> 1 ms |
| 200,000, 500 new | 368 ms | 13 ms | 51 -> 1 ms |
| 200,000, 5,000 new | 484 ms | 108 ms | 49 -> 5 ms |

| Simulated phones | Mid-range | Longest UI pause | Older | Longest UI pause |
|---|---|---|---|---|
| 87,000, none | 390 -> 0.2 ms | 90 -> 1 ms | 381 -> 0.2 ms | 101 -> 1 ms |
| 87,000, 1 new | 425 -> 1.7 ms | 75 -> 1 ms | 689 -> 1.6 ms | 135 -> 1 ms |
| 87,000, 500 new | 455 -> 13 ms | 75 -> 16 ms | 487 -> 15 ms | 62 -> 42 ms |
| 87,000, 5,000 new | 666 -> 236 ms | 145 -> 32 ms | 1,287 -> 408 ms | 184 -> 46 ms |
| 200,000, none | 1,059 -> 0.2 ms | 150 -> 1 ms | 1,756 -> 0.2 ms | 470 -> 1 ms |
| 200,000, 1 new | 1,029 -> 1.5 ms | 282 -> 1 ms | 1,761 -> 1.6 ms | 471 -> 1 ms |

These tables leave out the phone's own photo library, which was replaced by a fake that answers at once. The app still has to ask it for changes, so the real gain is smaller. With that cost **simulated** (the same filtered queries on a copy of Android's table, on the Linux test machine):

| Library | None found | 1 new |
|---|---|---|
| 10,000 | 10 -> 2.0 ms (5x) | 14 -> 5.7 ms (2.4x) |
| 87,000 | 155 -> 12 ms (13x) | 182 -> 35 ms (5x) |
| 200,000 | 385 -> 26 ms (15x) | 399 -> 71 ms (6x) |

If the phone were as slow as listing every photo in date order (3 / 60 / 305 ms), it would be 3x / 3.6x / 2.2x.

**What the user notices**

- When the photo library changes while Ente is open, or a photo is saved to the phone, this step runs without the full scan below. The pause it caused is gone.
- On resume, a full scan (`syncAll`) follows. It reads all IDs too and is not changed here. Both together went from 79 to 70, 1,023 to 695 and 1,859 to 1,523 ms at 10,000, 87,000 and 200,000 files (5 noisy runs each). Measured on its own, this step is 13-22% of the two. The longest pause on resume comes from the full scan and stays.
- Nobody was waiting for this step, so nothing appears sooner.

**Not faster**

- 5,000 new files in a 10,000-file library: 115 -> 107 ms.
- All 87,000 photos reported as changed at once: 7.0 -> 7.5 s, because everything is looked up in 174 queries.

**Same result**

I ran ten steps with the old and new code on libraries of 10,000, 87,000 and 200,000 files: nothing new, 1 and 5,000 new files, the same files again, files in several folders, edits, the first import on an existing account, and rows owned by this account, by another account, by both, by nobody, or waiting for an album. All rows of the four tables involved and all events with their contents are identical.

**Missed or duplicate photos**

- The sync lock still covers the whole step, from asking the phone to adding rows. A download to the phone takes the same lock, so it cannot land in between.
- Uploads, remote sync and the full scan do not take that lock, before or after this change. The IDs are now read just before they are used instead of at the start, so there is less time for a row to change unseen.
- If a row changes while the phone is answering, the result differs from today, for the better. A photo whose row was just removed but is still on the phone is added right away; today it waits for the next full scan. A row that was just added no longer gets a duplicate.
- One small new case: a photo edited since the last sync, then deleted from the phone and from Ente's local list during those milliseconds, can leave an entry without a photo. This can already happen with a photo taken and deleted at that moment. The app removes such an entry when its thumbnail cannot be loaded.
- The time of the last sync is still saved only after the rows are added, so a killed app repeats the step.

The lookup uses the existing unique index that starts with the local ID. I checked the query plan on SQLite 3.45.1 and 3.55.0.

**Risk:** low. No stored data format change and no network code.

**Not tested:** no phone, no iOS or Android run. The Linux test machine is x86; the phone settings slow down one CPU core, and very short "after" times can slip between the pauses. The iOS photo library was not simulated. Network conditions do not apply.

## Tests

- New `test/services/sync/local_sync_service_test.dart` (9 tests) runs the real sync against a real database and a fake photo library: nothing new, 2,100 photos with every kind of existing row, several albums, edits, a photo taken during a sync, downloads before and during a sync, rows that change while the phone answers, the first import, and the lookup compared with reading all IDs. On the old sync code only the "rows that change" test fails, as intended. Seven deliberately broken versions (for example only the first 500 IDs, no owner check, no lock) each fail at least one test.
- `flutter test test/services/sync test/db test/module test/ui/home test/services/collections_service_test.dart`: all 287 pass.
- `flutter analyze` on the Photos app: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
