10WH (10x Win Hunt)

## Description

The backup status screen stutters while a very large backup is running. **You only notice this with thousands of waiting photos and this screen open.** With 100 or 1,000 waiting photos every frame was already fast enough. Uploads do not get faster.

**Cause.** `build()` in `backup_status_screen.dart` filtered, sorted and indexed the whole queue, and it ran on every progress update of every upload.

**Fix.** Each queued item has its own notifier. A progress update rebuilds only that file's card. The list is put in order again only when an item is added, removed or gets another status, or when an upload is added to the history. The order comes from one pass per status instead of a sort, and is the same as before.

**Time to build one frame during progress updates**, median (90th percentile), Linux test machine, 5 runs each, before and after alternating, compiled (profile) build, 87,000 files in the library:

| Waiting photos | Before | After |
| --- | --- | --- |
| 100 (2 runs) | 1.5 (1.6) ms | 0.8 (0.9) ms |
| 1,000 | 1.9 (2.0) ms | 0.8 (0.8) ms |
| 8,000 | 4.3 (7.9) ms | 0.8 (0.9) ms |
| 40,000 | 32 (46) ms | 0.8 (0.9) ms |

A frame has 16.7 ms at 60 Hz. At 40,000 the UI thread spent 32% of the time building frames, now 1.5%. On a simulated mid-range phone (2 runs): 1.7 -> 0.7 ms at 1,000, 13 -> 0.8 ms at 8,000 and 71 -> 0.7 ms at 40,000.

**Other moments**, Linux test machine, 5 runs:

| | 8,000 waiting | 40,000 waiting |
| --- | --- | --- |
| Scrolling during progress, median frame | 5.3 -> 2.4 ms | 34 -> 2.4 ms |
| A file finishes and the next starts, 90th percentile frame | 7.9 -> 3.8 ms | 41 -> 32 ms |
| Opening the screen, longest frame | 5.3 -> 7.1 ms | **28 -> 66 ms (slower)** |
| Queue cleared, longest frame | not measured | 18 -> 11 ms |
| Queue filled again, longest frame | not measured | **40 -> 54 ms (slower)** |

**What is left.** With 40,000 waiting photos there is still one slow frame when a file finishes, and opening the screen has one slower frame than before. I did not look into the cause of the slower opening; the extra object per waiting photo is the likely one.

**How often progress arrives.** At most once per 64 KB and once per whole percent. With the real upload code on a simulated network, 3 MB photos gave 46 updates each: 38 a second at 20 Mbit/s and 95 a second at 50 Mbit/s. They come in bursts, so they fell into about 4 and 12 different frames a second. The benchmark above sent 100 updates a second, evenly spread, which gave about 17 frames a second. So on a slow connection the old stutter was less frequent than in the benchmark.

**Together with the fix for the freeze when a large backup is queued** (separate PR, merges cleanly): that one does not change progress updates. With both, frames during progress still go from 3.6 to 0.8 ms at 8,000 and from 33 to 0.8 ms at 40,000 (3 runs). Filling the queue again while the screen is open is then not slower: longest frame 20 -> 11 ms (2 runs).

**Risk:** low. One screen, no stored data.

**Not tested:** no phone, no iOS or Android run. The test machine is x86 Linux, and the phone numbers come from slowing down one CPU core. The older phone simulation, and scrolling and opening on a simulated phone, were not measured. Thumbnails came from memory. Memory use was not measured.

## Tests

- New `backup_status_screen_test.dart`:
  - 10 random runs of 150 steps through the real `UploadQueue`: files added, started, failed, cleared, added again, finished. After each step the list must equal a full sort of the queue, followed by the history. The old code passes this too, so the order did not change.
  - A progress update rebuilds only the card of its file. This fails on the old code.
  - Scrolled down, the list keeps its scroll position and its cards when a file above finishes.
- `flutter test test/ui/settings/backup test/module/upload`: all 84 pass. Merged with the queue freeze fix: all 91 pass. The full app test suite was not run.
- `flutter analyze` on the backup settings folder and the new test: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
