10WH (10x Win Hunt)

## Description

The app freezes while it queues a large backup: about 0.8 s for 8,000 waiting photos and 4 s for 40,000 on the Linux test machine, and longer on a phone.

**Who gains.** People backing up a large library for the first time. The whole queue is rebuilt at every app start until that backup is finished, and when a sync starts again after a lost connection, so they hit this freeze each time. **Who does not:** an account with a few new photos. With 100 waiting photos the freeze was already 2 ms.

**Cause.** `FileUploader` fires one `BackupUpdatedEvent` per queued file (`file_uploader.dart:66`). The event bus has one stream for all event types, so each event is delivered to every subscription in the app, whatever type it listens for. The queueing loop (`remote_sync_service.dart:763`) does not wait between files, so all those deliveries run before the next frame: 40,000 files x 135 subscriptions is 5.4 million.

**Fix.** Changes made in one go are merged into one event. If an item is both added and removed in one go, the changes so far are sent first, so the order stays right.

**Longest freeze while queueing**, from the start of the sync through the real queueing loop, with 135 subscriptions (median, 90th percentile in brackets):

| Waiting photos | Linux test machine | Mid-range phone (simulated) | Older phone (simulated) |
| --- | --- | --- | --- |
| 100 | 1.7 -> 0.1 ms | 2.0 -> 0.5 ms | 2.0 -> 0.2 ms |
| 1,000 | 63 (69) -> 0.7 (0.9) ms | 61 (129) -> 0.8 (3.7) ms | 111 (275) -> 1.3 (23) ms |
| 8,000 | 800 (846) -> 38 (49) ms | 2,672 (3,099) -> 39 (92) ms | 4,913 (5,376) -> 108 (199) ms |
| 40,000 | 4,068 (4,230) -> 160 (176) ms | 15,403 (15,977) -> 577 (695) ms | 24,877 (26,739) -> 952 (973) ms |

5 or 6 runs per cell, before and after alternating, compiled (profile) builds.

**The freeze depends on the number of subscriptions**, so I counted them in the running app: 133 to 137 when the queue is filled at app start (one of them belongs to the benchmark), and about 188 after visiting every tab and scrolling. With only the services running there are 72. With 72, on the Linux machine: 16 -> 0.3 ms (1,000), 466 -> 32 ms (8,000), 2,268 -> 148 ms (40,000).

**Share of the whole flow** (medians):

| | 8,000 photos | 40,000 photos |
| --- | --- | --- |
| Sync start until all is queued, Linux | 1,138 -> 398 ms | 4,689 -> 776 ms |
| Same, mid-range phone (simulated) | 3.5 -> 0.9 s | 16.8 -> 1.9 s |
| Same, older phone (simulated) | 6.5 -> 1.6 s | 28.0 -> 3.7 s |
| App start until all is queued, whole app on Linux | 5.1 -> 4.0 s | 8.9 -> 4.9 s |
| Peak memory during the sync, no UI, Linux | 567 -> 425 MB | 1,013 -> 470 MB |
| Peak memory, whole app on Linux | 1,148 -> 845 MB | 1,472 -> 964 MB |

The uploads themselves do not get faster. This removes a freeze, it does not shorten the backup.

**What is left.** With 40,000 photos, 160 ms remains on the Linux machine (223 ms with the whole app running). About half of it is creating a queue entry and its futures for each file, plus 8 ms to copy the one big change. I did not split the rest. Preparing the file list before that also blocks for about 100 ms, as it did before.

**Bad conditions**, old and new compared in one run each, with 1,000 photos and also 8,000 for the ones marked *: connection lost, connection back, Wi-Fi to mobile data and back, stop during the backup*, stop while queueing* (what logout does), queued again after a stop*, and uploads that fail straight away. The queue and what a listener has collected end the same in every case. Stopping while 8,000 photos are being queued froze for 1,531 ms, now 78 ms. Files that fail one by one still send one event each, so that case is not faster.

**Risk:** low to medium. The change is small, but it sits on the path of every backup status update.

- The event now arrives a moment later, still before the next frame. Two places listen: the backup status screen and the upload icon in the viewer. I ran 195 random sequences through both real widgets with the old and the new code, including items removed and added again and a second screen opened between two changes. All ended the same.
- A file that went from "uploading" to "uploaded" in one go would lose the icon's "uploaded" animation. The uploader always waits for the upload in between, so I found no way to get there.
- An error in a listener cannot block later events: the waiting changes are cleared before they are sent.

**Not tested:** no phone, no iOS or Android run. The test machine is x86 Linux, and the phone numbers come from slowing down one CPU core, where freezes under about 100 ms can slip between the pauses. The server and the photo library were simulated and uploads never finished. The whole app was measured on the Linux machine only, without photo permission, and without the machine learning, name-a-face and download banners on screen, so a real phone can have a few more subscriptions.

## Tests

- Not in this PR: temporary tests for merging and order, removed then added, added then removed, a change made during delivery, an error while sending, 200 random sequences through the real `UploadQueue`, and 500 files queued through the real `FileUploader` giving one event. All passed with the fix, and the last one failed without it.
- The full Photos test suite passed with those tests included (1,044). After removing them, `flutter test test/module/upload`: all 72 pass.
- There are no widget tests for the two listeners. The comparison above was a temporary benchmark and is not in this PR.
- `flutter analyze` on the changed files: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
