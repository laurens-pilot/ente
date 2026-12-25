10WH (10x Win Hunt)

## Description

The Similar images page freezes in libraries with thousands of groups of similar photos, once when it opens and again on a bulk delete. It only helps people who have machine learning (face recognition and search) turned on, because the page needs it, and only those with a few thousand groups or more. **At a few hundred groups there is no noticeable difference.**

**Cause** (`similar_images_page.dart`, both on the UI thread):

- Delete compared every group with every photo to delete (line 1047).
- Opening the page preselects the extra photos one by one, and each step went through the whole selection so far (line 652).

**Fix.** Delete looks up the group of each photo in a map. The preselection is made in one go. The rest of the delete flow, including the order of the requests, is unchanged.

### Before and after

The real page in a release-mode build on x86 Linux. Freeze = the longest time the UI thread is blocked. "Slow phone" is a simulation that keeps pausing the app on one core, not a real phone.

| | Groups | Before | After |
|---|---|---|---|
| Freeze on open, slow phone | 400 | 389 ms | 393 ms |
| | 3,600 | 640 ms | 476 ms |
| | 9,877 | 1,754 ms | 564 ms |
| Freeze on delete, slow phone | 400 | 147 ms | 179 ms (noise, see below) |
| | 3,600 | 259 ms | 86 ms |
| | 9,877 | 1,084 ms | 150 ms |
| Freeze on open, Linux machine | 9,877 | 723 ms | 185 ms |
| Freeze on delete, Linux machine | 9,877 | 399 ms | 47 ms |
| Tap Delete until the list has updated, Linux machine | 9,877 | 401 ms (386 to 423) | 41 ms (28 to 65) |

Slow phone: median of 5 app runs (4 at 9,877 groups). Linux: median of 3 app runs with 4 rounds each; the last row pools the 12 rounds and shows the range. At 400 groups, single deletes ranged from 60 to 257 ms in the simulation, and whichever version ran second was slower. The delete code itself takes under 1 ms there, before and after.

**Share of the flow** at 9,877 groups, Linux machine: the old loops were about 380 of the 403 ms freeze on delete, and about 560 of the 718 ms on open. Deleting 4,696 photos including the trash requests went from 842 to 396 ms with an instant server, and from 2.3 to 1.9 s with a 300 ms server.

**The group counts are an assumption.** They come from synthetic libraries of 87,000 photos, searched with the app's own grouping code: 8% burst photos gave 1,424 groups, 20% gave 5,895 and 35% gave 9,877. The 400 and 3,600 cases are cut from the largest one. We do not know how common such libraries are.

**Risk:** low to medium. The change is small, but it is in the code that decides which photos are deleted. One difference in theory: a photo in two groups used to be selected and then unselected on open, and now stays selected. The grouping code puts a photo in at most one group.

**Not fixed here:** on main the page can freeze for good when a selected photo's device copy is gone. That is fixed separately. The benchmark avoids it by giving the first thumbnails an image to load.

**Not tested:**

- No phone, no Android or iOS run.
- How many users have thousands of groups.
- The failed-request cases on the page with more than 400 groups.
- Adding kept photos to other albums over the network: no such request was sent in the page runs. The list of those photos is covered by the tests.
- One group of 5,000 photos on the page. In the delete code alone it is about the same as before (37 and 35 ms).

## Tests

- New `test/models/similar_files_test.dart` compares groups, deleted photos and album additions with the old algorithm on 500 random inputs, including photos in several groups and duplicate upload IDs.
- The old and new page showed the same content after a delete at 400, 3,600 and 9,877 groups. At 400 groups they also matched when the trash request failed and when adding to an album failed.
- `flutter test` on the new test, `selected_files_test.dart` and `test/ui/tools`: all 36 pass. `dart format` and `flutter analyze` on the three Dart files: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
