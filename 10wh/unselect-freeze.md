10WH (10x Win Hunt)

## Description

The app can freeze for good when you unselect photos. We found it when a benchmark of the Similar Images page never finished.

**Cause.** When a thumbnail finds that the device copy of an uploaded photo is gone, it sets `file.localID = null` (`thumbnail_widget.dart:380`, and `zoomable_image.dart:485` in the viewer). `localID` is part of `EnteFile.hashCode`. If that photo is selected at that moment, the selection's `Set` still has it under its old hash and can no longer find it. `SelectedFiles.unSelectAll` then calls `Set.removeWhere`, which searches for the old slot in a loop with no exit. In debug and test builds Dart stops there with an assertion. Release builds have no such check, so the UI thread spins until the app is killed.

**How to get there.** Select photos whose thumbnails have not loaded yet, for example a whole day from its header. Scroll so that a photo whose device copy is gone tries to load, then unselect it by swiping, by the day header, or through an action that unselects photos. The picker that other apps open (`external_media_picker_page.dart`) is not affected, because it already changes files through `mutateFile`.

Two milder effects of the same cause: tapping such a photo does not unselect it, and `retainFiles`, which the map uses, keeps it selected.

**Fix.** `SelectedFiles` now removes files one by one and rebuilds the set if one of them cannot be found. This covers every way a selected file's IDs can change, not only the two places above.

| Unselecting | Before | After |
| --- | --- | --- |
| 1 photo whose device copy is gone | never returns (stopped after 10 s, 20 photos selected) | 12.8 ms (87,000 selected) |
| 1 photo out of 87,000 selected | 1.2 ms | 1.4 ms |
| All 87,000 selected photos | 5.6 ms | 8.8 ms |

Medians of 11 runs in a compiled Dart program with a small class that has the same `==` and `hashCode` as `EnteFile`, on the Linux test machine. A phone is slower.

**Risk:** low. One class, no stored data. The order of the selection stays the same. Normal unselecting gets slightly slower, as the last two rows show; at 200,000 photos, unselecting all goes from 17 to 29 ms.

**Not tested:** no phone. We do not know how often users hit this. The Similar Images page froze in 3 of 3 benchmark runs, but there every device copy fails to load, which is not normal.

## Tests

- New tests in `test/models/selected_files_test.dart`: unselect, tap and retain with two files whose `localID` was cleared. All three fail on the old code.
- `flutter test test/models test/ui/viewer/gallery test/ui/device_picker test/ui/map test/ui/tools`: all 236 pass.
- `flutter analyze` on the two Dart files: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
