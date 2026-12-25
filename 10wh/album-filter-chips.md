10WH (10x Win Hunt)

## Description

When you open an album, a person or a result page, and each time you tap a filter, the app works out which filter chips to suggest. For the face chips it read the cluster of every face in the library and then used only the entries for the files on the page (`curateFaceFilters`, `hierarchical_search_util.dart:547`). In a large library that delayed the chips and froze the page for a moment, even for an album of 50 photos.

Now it reads clusters only for the files on the page, through a new query, `get_file_id_to_cluster_ids_for_files`. No existing query took file IDs.

- Up to 5,000 files, the query looks up each file through the existing index on `face_clusters.face_id`, which starts with the file ID. There is no schema change.
- Above 5,000 files, one pass over the table is faster than a search per file, so it scans once and keeps only the page's files. The break-even point was about 1,500 files in the 10k library, 5,000 in the 87k one and 10,000 in the 200k one.
- It does not join the `faces` table. A person synced from another device can have clusters for faces that are not indexed on this device yet, and a join would drop their chips.

**Who gains:** people who have turned on face recognition and have a large library. Without face data there is nothing to read, so nothing changes.

**This does not make the photos appear sooner.** They load first, as before. The chips appear sooner, and a stutter just after the page opens goes away.

Median time until the chips are ready, with the longest UI freeze in brackets, in ms:

| Library | Page | Before | After |
|---|---|---|---|
| 10k | 50 files | 16 (6) | 3 (1) |
| 10k | 2,000 files | 21 (4) | 17 (4) |
| 87k | 50 files | 112 (45) | 7 (1) |
| 87k | 2,000 files | 120 (41) | 28 (3) |
| 87k | 20,000 files | 230 (55) | 151 (35) |
| 87k | whole library | 629 (169) | 606 (156) |
| 87k | filter tap, 1,015 results | 211 (86) | 70 (7) |
| 200k | 50 files | 334 (87) | 15 (1) |
| 200k | 2,000 files | 338 (101) | 35 (3) |
| 200k | 20,000 files | 609 (201) | 196 (32) |
| 200k | whole library | 1,408 (406) | 1,497 (398) |
| 200k | filter tap, 2,196 results | 572 (87) | 178 (33) |

Simulated phones, same units:

| Library | Page | Mid-range, before | Mid-range, after | Older, before | Older, after |
|---|---|---|---|---|---|
| 87k | 50 files | 326 (145) | 7 (2) | 512 (174) | 72 (55) |
| 87k | 2,000 files | 359 (114) | 51 (21) | 640 (241) | 129 (53) |
| 87k | 20,000 files | 805 (199) | 375 (79) | 1,220 (367) | 838 (229) |
| 87k | whole library | 1,577 (525) | 1,623 (518) | not run | not run |
| 87k | filter tap, 1,015 results | 525 (205) | 120 (25) | 1,095 (326) | 209 (48) |
| 200k | 50 files | 1,016 (526) | 31 (17) | 1,699 (524) | 14 (41) |
| 200k | 2,000 files | 967 (349) | 70 (24) | 1,415 (467) | 125 (45) |

Each cell is the median of 5 to 9 runs, old and new alternating in one process.

Whole-library pages are not faster. The differences in those rows are noise: in more runs of the face step alone (72 pairs at 87k, 36 at 200k), the medians before and after were 217 and 207 ms at 87k, and 495 and 501 ms at 200k.

Share of the whole flow: loading the photos of a 1,414-file album from the database took 9 ms, and the chips then took 159 ms, now 22 ms. For the 87k filter tap, finding the matching files is about 48 ms of both totals and does not change. The rest of the time after this fix goes to the other kinds of chips.

Peak memory grew by about 20 MB when opening a 50-file page in the 87k library, and by 24 to 49 MB for a 2,000-file page in the 200k one. Both are now 0 to 2 MB. For whole-library pages it did not change beyond noise.

**Risks**

- The chips, their order, names, counts and cover photos matched the old code in every case compared (see Tests).
- Chips with the same count can already swap places between two openings, because the clusters of one photo arrive in random order. That is unchanged.
- One malformed face ID anywhere in the library used to remove all chips from every page. It no longer affects other files' pages.

**Not tested:** no phone was used, and nothing was run on iOS or Android. All numbers come from an x86 Linux machine with made-up libraries, about one face per photo. The phone rows are the same program slowed down by pausing it, set to match a gallery load measured on a mid-range phone. The older-phone setting has no real phone behind it. Each pause freezes the UI by itself, so most of the freeze left in those rows is the simulation.

## Tests

- New Rust test: duplicate IDs, a file without clusters, a face missing from `faces`, IDs that are prefixes of each other, an empty list, and a list long enough to use the scan.
- New Dart test of `curateFaceFilters` against the real Rust store: an empty page, no face data, files without an upload ID, a duplicate file, several faces of one person in a photo, an ignored person, manual assignments and unnamed clusters. It passes with the old code too. Like the other bridge tests, it is skipped unless `ENTE_PHOTOS_FRB_LIBRARY` is set.
- Compared old and new chips on made-up libraries of 10k, 87k and 200k files, 34 pages in all, including two without face data. With the random order fixed, all chips were identical.
- `cargo test -p ente-photos`, `cargo clippy` with warnings as errors, `cargo fmt --check`, `flutter analyze` and `dart format` on the changed files, and 141 related Dart tests pass. The full lint script was not run.

The generated bindings are git-ignored. To rebuild them, run `flutter pub get` in `mobile/`, then `cargo codegen frb photos` in `rust/`.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
