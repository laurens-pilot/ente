10WH (10x Win Hunt)

## Description

**This is a narrow fix.** It helps when tens of thousands of photos are selected, and when sharing a person with thousands of photos. Ordinary scrolling, and selections of a few thousand photos, feel the same as before.

**What was slow.** Each gallery tile that scrolls into view asks whether its photo is selected. `SelectedFiles.isFileSelected` (`lib/models/selected_files.dart`) answered by comparing the photo with every selected photo until one matched. After Select All, each tile cost more the further down you scrolled. Creating a link for a person's photos (`_filesToShare` in `share_person_sheet.dart`) did the same for every photo, so the time grew with the square of the number of photos.

**The fix.** The selection is already a hash set, so look the photo up there first. If there is no equal photo, run the same scan as before. The scan is still needed to find another version of the photo, for example one selected before its upload finished.

Time to build a frame while scrolling fast, median and p90. The last column is how many frames took longer than 16.7 ms to build:

| Library | Where | Before (ms) | After (ms) | Over 16.7 ms |
|---|---|---|---|---|
| 200k rows, all 173,912 selected | top | 1.48 / 2.77 | 1.42 / 2.43 | 0 of 316 → 0 of 313 |
| | 10% down | 2.42 / 7.74 | 1.20 / 2.00 | 3 of 317 → 0 of 316 |
| | halfway | 10.75 / 17.97 | 1.17 / 1.71 (9x) | 69 of 315 → 0 of 314 |
| | 90% down | 18.20 / 32.91 | 1.19 / 1.78 (15x) | 176 of 315 → 0 of 314 |
| | dragging the scrollbar | 56.20 / 66.00 | 8.48 / 17.60 (6.6x) | 200 of 217 → 28 of 216 |
| 87k rows, all 75,739 selected | halfway | 5.50 / 9.58 | 1.28 / 1.82 (4.3x) | 6 of 318 → 0 of 314 |
| | 90% down | 8.46 / 17.18 | 1.18 / 1.63 (7.2x) | 28 of 315 → 0 of 315 |
| 87k rows, 10,000 selected | selected tiles | 1.86 / 3.42 | 1.26 / 1.75 | 0 of 191 → 0 of 191 |
| Nothing selected | halfway, 200k | 0.99 / 1.23 | 0.96 / 1.22 | 0 of 321 → 0 of 319 |

Picking a person's photos for a link. This step freezes the screen while the "creating link" dialog shows. The rest of the flow, creating the album and adding the photos over the network, is unchanged:

| Photos of the person | Before | After |
|---|---|---|
| 1,000 | 4.4 ms | 0.05 ms |
| 5,000 | 107 ms | 0.9 ms |
| 20,000 | 1,900 ms | 2.7 ms |

Simulated slow phones, all selected, halfway down. The simulation pauses the app, so 4 to 13% of frames are late even with nothing selected (not checked for "Older, 200k"):

| | Over 8.3 ms | Over 16.7 ms |
|---|---|---|
| Mid-range, 200k | 253 of 280 → 30 of 272 | 240 of 280 → 29 of 272 |
| Mid-range, 87k | 140 of 276 → 37 of 269 | 109 of 276 → 37 of 269 |
| Older, 200k | 255 of 272 → 36 of 267 | 234 of 272 → 34 of 267 |
| Older, 87k | 154 of 271 → 29 of 271 | 125 of 271 → 25 of 271 |

**What does not get faster**

- Tiles that are not selected still pay for the scan. After Select All on 200k, scrolling through 1,500 photos you then unselected takes 15.0 ms per frame (16.6 before). A second index would bring that to about 1 ms. I left it out: it has to be rebuilt after every change and kept correct when a photo's IDs change, for a rare case.
- Select All, selecting or unselecting one photo, and swipe selection. They do not use this check for each photo, and I saw no consistent change.

**Risk: low.** The new path only answers "selected" when the photo it finds also passes the existing match rule, so it cannot say yes where the scan would say no. In every other case the old scan decides. With one photo selected, the extra lookup adds about 50 ns per unselected tile.

**Not tested.** No Android or iOS device. Times are from a release-style build on x86 Linux and cover building frames, not drawing them. Most thumbnails were kept from loading. The person sheet itself was not opened; only its photo-picking step was timed. Slow networks and dropped connections do not apply, because this code makes no requests.

## Tests

- New tests in `selected_files_test.dart`:
  - 200 random sequences of selection changes, comparing every answer with a full scan. They include photos without IDs, trash items, placeholder tiles and photos whose IDs changed while selected.
  - A photo stays selected when its local ID is cleared, and when it was selected before its upload.
  - A photo without any ID is still never shown as selected.
  - Finding a selected photo does not read the whole selection. This one fails on the old code.
- Removing either the match check or the fallback scan makes these tests fail.
- With a temporary test, compared old and new answers on generated libraries of 10k, 87k and 200k files: about 96,000 checks, no differences.
- `flutter test` on the 13 test files that use the selection: 94 passed.
- `flutter analyze` on Photos and `dart format`: clean.
- Scrolling with everything or nothing selected: 5 runs of each version, alternating. Other cases: 2 or 3 runs each.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
