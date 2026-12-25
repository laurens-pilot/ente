10WH (10x Win Hunt)

## Description

`getImageDimensions` read the whole photo into memory and decoded every pixel, only to return its width and height. This happens for every photo shared into Ente from another app (once per upload, `upload_data.dart:423`) and in the info panel when a file has no stored dimensions (`file_properties_item_widget.dart:77`). Normal camera-roll backup does not use it. On a 200 MP photo it took 2.5 s and 2.7 GB on the Linux test machine.

It now asks Flutter for the image header (`ImageDescriptor`), which already has the size with the EXIF rotation applied.

**This step** (median, extra peak memory; 5-7 runs, 3 for 200 MP on the phone settings):

| Photo | Linux test machine, before | Linux test machine, after | Mid-range phone (simulated) | Older phone (simulated) |
|---|---|---|---|---|
| 12 MP JPEG | 281 ms, +167 MB | 1.4 ms, +8 MB | 681 -> 1.4 ms | 1,233 -> 1.5 ms |
| 50 MP JPEG | 654 ms, +669 MB | 3.6 ms, +29 MB | 1,600 -> 5.4 ms | 2,825 -> 4.6 ms |
| 200 MP JPEG | 2,532 ms, +2,708 MB | 18 ms, +116 MB | 6,417 -> 33 ms | 11,222 -> 60 ms |
| 12 MP PNG | 268 ms, +217 MB | 3.9 ms, +43 MB | | |
| 12 MP WebP | 227 ms, +163 MB | 0.6 ms, +4 MB | | |
| 720 px JPEG | 6.8 ms, +17 MB | 0.2 ms, +1 MB | 7.7 -> 0.2 ms | 7.3 -> 0.2 ms |

**The whole preparation of a shared photo** (`getUploadDataFromEnteFile`, before encryption and upload) gets 3-4x faster and needs about a quarter of the memory, not 100x:

| Linux test machine | 12 MP | 50 MP | 200 MP |
|---|---|---|---|
| Thumbnail (simulated, see below) | 74 ms, +43 MB | 300 ms, +159 MB | 1,195 ms, +621 MB |
| Hash | 6 ms, +5 MB | 22 ms, +5 MB | 84 ms, +7 MB |
| Dimensions, before -> after | 286 -> 1.3 ms | 654 -> 4.5 ms | 2,670 -> 19 ms |
| EXIF | 1.7 ms, +4 MB | 4.9 ms, +15 MB | 17 ms, +59 MB |
| **Total before** | **374 ms, +196 MB** | **960 ms, +690 MB** | **3,714 ms, +2,719 MB** |
| **Total after** | **88 ms, +53 MB** | **333 ms, +159 MB** | **1,323 ms, +620 MB** |

Total for 12 MP on the simulated phones: 847 -> 203 ms (mid-range), 1,653 -> 343 ms (older). Four 12 MP photos at once, as the uploader does: 874 -> 212 ms, +494 -> +134 MB. The network upload that follows takes seconds on a phone, so what matters most here is memory.

**What changes in the result**

I compared old and new on 199 inputs: JPEG (baseline, progressive, CMYK, gray), PNG (interlaced, 16 bit, animated), WebP (lossy, lossless, animated), GIF, BMP, all 8 EXIF orientations, 1x1, very wide, empty, random, cut-off and damaged files. 140 are identical, including every orientation. The other 59 fall into two groups:

- 48 cut-off or damaged files whose header is still readable returned null and now return the header size. That is fine for both callers: the upload stores the size (as it already does for camera-roll photos, where it comes from the system), and the info panel shows it instead of nothing. Nothing uses a missing size to detect a broken file.
- 11 images with a side over 16,384 px returned a size capped to the GPU's texture limit, for example 16384x10 for a 20000x10 image. They now return the real size. Phones with a lower limit capped earlier.

HEIC and AVIF go through the phone's own decoder, which I could only check by reading the Flutter and Skia source. The old code decoded *to* the size in this same header, so the numbers match there too, rotated or not. On iOS the header read does not decode. On Android, Flutter starts a full HEIC/AVIF decode in the background as soon as it opens the file, so the function returns early but that decode still runs: expect a smaller memory win for those photos.

**Left alone**

- The remaining +116 MB at 200 MP is the 58 MB file, mapped and then copied by Flutter. Reading only the first 256 KB of a JPEG brings it to +1 MB, but the thumbnail and EXIF steps load the whole file anyway, so the total peak would not change. It would also be wrong for WebP, which stores its rotation at the end.
- The thumbnail step is now the peak. On Android the plugin decodes the full photo at 2 bytes per pixel to make a 1080 px thumbnail. That needs its own change.

**Risk:** low. One function, no stored data format change, no database or network code.

**Not tested:** no phone, no iOS or Android run. The test machine is x86 Linux with a software GPU, so texture memory is counted in the numbers above. The phone settings slow down one CPU core; very short "after" times can slip between the pauses. The thumbnail plugin does not run on Linux, so I replaced it with C code that does the same steps (full decode, scale, JPEG at quality 25). Account size, slow networks and dropped connections do not apply: this reads one local file and writes nothing.

## Tests

- New `test/utils/image_util_test.dart`: all 8 EXIF orientations from a path and from bytes, a JPEG with missing pixels, and garbage, empty and missing files. The orientation and unreadable-file tests also pass on the old code; the missing-pixels test fails there, as intended.
- `flutter test test/utils test/module test/ui/viewer/file`: all 418 pass.
- `flutter analyze` on the Photos app: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
