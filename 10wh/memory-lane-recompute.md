10WH (10x Win Hunt)

## Description

Memory Lane recalculated the timeline of every person, plus up to 20 unnamed face groups, on each cold start more than 2 hours after the last calculation. It did this even when nothing had changed. This hits everyone with face recognition on, and large libraries most.

**Cause:** `_queueFullRecompute` (`memory_lane_service.dart:89`) queues everyone, and the only check is the age of the last result. `_computeTimeline` then loads the files again for each person (line 561) and reads the faces photo by photo (line 758).

**Fix:** each result now stores a fingerprint of what it was calculated from: the faces, whether each photo can be used (deleted, hidden, video, no date), its capture time, the birth date cutoff and the logic version. At the next launch one scan of the files table gives the current values, and people with the same fingerprint are skipped. `force: true` always recalculates.

Desktop Linux (x86), release build, 87,000 files, 50 people and 20 unnamed groups, median:

| 87k files | Before | After | Runs (before / after) |
|---|---:|---:|---:|
| Nobody changed | 14,200 ms | 387 ms | 5 / 5 |
| Everyone changed | 14,681 ms | 15,171 ms (+3%) | 5 / 5 |

- The table is **the recalculation alone**. It runs in the background after launch, so the app does not open faster. The gain is less CPU work after launch. I did not measure this version's share of a whole launch.
- Peak memory with nobody changed was 414-418 MB, against 436-446 MB before. With everyone changed it was about the same, apart from one run at 497 MB.
- The first launch after the update still recalculates everyone once.

### Safety of the skip

- The timeline and its fingerprint are in the same file and written together, so they cannot disagree. A failed or cancelled calculation stores nothing.
- Without filled-in local dates, or with more than 50 faces that have no detection result, no fingerprint is stored and the person is recalculated as before.
- **Known gap:** if detection runs again and changes the score, blur or size of a face but keeps its ID, the skip does not notice. A full recalculation every 14 days limits this.
- Older app versions ignore the new fields and drop them when they rewrite the file.
- Unnamed groups are covered. Local gallery mode works as before and never skips.

## Tests

- New unit tests and tests with the real databases and Rust library: each input that matters is changed, and the next launch must notice it. Without `ENTE_PHOTOS_FRB_LIBRARY` the database tests are skipped.
- `test/services/memory_lane`, `test/db`, `collections_service_test.dart` and the Memory Lane widget tests: all 62 pass. `flutter analyze` on the Photos app: no issues.
- Not committed: 1,600 launches with random changes, each compared with a full recalculation. 853 were skipped and none was wrong. With the capture time deliberately left out of the fingerprint, the same check found 70 wrong timelines.
- Not committed: old and new builds gave byte-identical timelines at 87k, both with nobody and with everyone changed.
- Not committed: the process was killed at 12 moments at 10k files. The cache stayed readable, and the timelines after the next launch equalled a full recalculation.

**Not tested:** a phone (Android or iOS), a simulated slow phone, a whole app launch, before/after timings at sizes other than 87k, only a few people changed, and first launch after the update. Photos and faces were generated, and face crops were placeholder files. Network does not apply.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
