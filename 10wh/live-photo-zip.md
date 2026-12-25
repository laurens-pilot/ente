10WH (10x Win Hunt)

## Description

Backing up a Live Photo from iOS packs the image and the video into one zip. The app did this with `package:archive` (`mobile/apps/photos/lib/module/live_photo/archive.dart:32`), which deflates HEIC and MOV data that is already compressed, computes CRC32 in Dart, and holds each compressed part in memory. It runs once per Live Photo, for everyone who backs up from an iPhone or iPad.

The archive is now written by the `ente-live-photo` Rust crate that already extracts it: entries are stored, not deflated, and data is streamed. Web uploads already store their entries, so other clients already read such archives.

| Zip step, called from Dart | Before | After | Ratio |
| --- | --- | --- | --- |
| HEIC 12 MP + HEVC MOV, 7.6 MB | 210.6 ms | 4.2 ms | 50x |
| JPEG 12 MP + H.264 MOV, 11.5 MB | 325.5 ms | 8.9 ms | 37x |
| 4 + 8 MB random bytes | 348.0 ms | 11.3 ms | 31x |
| 50 + 10 MB random bytes | 1641 ms | 30.0 ms | 55x |
| 0.5 MB in total | 12.4 ms | 0.4 ms | 31x |
| Peak memory added, 4 at once, 60 MB each | 480-600 MB | 1 MB | |

Medians of 5 to 11 runs, before and after interleaved in one AOT (profile) build. Memory is one run after and two before.

What this means for the whole upload of one 7.6 MB Live Photo (hash, zip, encrypt, then send to a local server with limited bandwidth and a 50 ms delay per request):

| Link | Before | After | Less time |
| --- | --- | --- | --- |
| 100 Mbps | 1051 ms | 851 ms | 19% |
| 50 Mbps | 1676 ms | 1464 ms | 13% |
| 10 Mbps | 6595 ms | 6362 ms | 4% |
| 10 Mbps, 300 ms delay (2 runs) | 7339 ms | 7145 ms | 3% |
| 100 Mbps, 12 photos, 4 at a time (2 runs) | 8.2 and 8.9 s | 7.8 and 7.8 s | about 9% |
| 1 Gbps, 24 photos, 4 at a time | 5667 ms | 2865 ms | 49% |

Five runs at 50 and 100 Mbps for one photo, three at 10 Mbps and 1 Gbps.

The network dominates, so this is mainly a CPU and memory win. Local work without the network drops from 291 to 70 ms per Live Photo (4.2x), or from 751 to 160 ms on a simulated slow core. PhotoKit export, EXIF and thumbnail generation are not in these numbers. Estimate for a first backup of 10,000 such Live Photos: about 44 minutes less CPU time on the test machine, and more on a phone.

**Size.** Stored archives are 0.2-0.3% larger for the samples with uncompressed audio in the MOV (15 KB on 7.6 MB, 33 KB on 11.5 MB) and 0.02% larger with AAC audio. The extra bytes cost more time than the CPU saves only below roughly 0.6 Mbps.

**Why not a smaller Dart change?** Storing with `package:archive` takes 36.3 ms for the 7.6 MB sample (5.8x) because CRC32 stays in Dart, and local work ends at 124 ms instead of 70 ms. It is the fallback if a new bridge function is unwanted. The Rust library grows by about 90 KB.

**Unchanged**
- Entry names, including upper-case and missing extensions. One exception: a file name ending in a bare dot now gives `image` instead of `image.`, which the app, web and both CLIs reject.
- The dedup hash comes from the image and the video, never from the zip. Nothing in the upload code looks at the zip bytes; only its length is compared, when a multipart upload resumes (see Risks).
- Errors. A full disk or quota still stops the sync as "device storage full", and a source file that disappears is still a `FileSystemException`, which sync ignores on purpose. The caller still deletes a failed archive. The quota mapping also applies to extraction now.

**Risks**
- If the app is updated while a Live Photo over 20 MB is partway through a multipart upload, the rebuilt archive has a different length. The existing size check fails that attempt once, drops the partial upload, and the next sync starts that file again. This comes from reading the code; it was not run.
- Entry timestamps are now fixed at 1980-01-01 instead of the temporary file's time. No current client reads them.
- Rust must be initialised before an upload. Foreground and background startup both already do that first.

**Not tested:** a phone, or any iOS build. All numbers are from an x86 Linux host. The images and videos were encoded with x265/x264 from an upscaled real photo with synthetic sound, not taken by an iPhone. The slow device and the network limits are simulated.

## Tests

- New Rust tests: names and bytes round trip, entries are stored, missing source, full disk (`/dev/full`), quota errors.
- New Dart tests through the real bridge: the archive is read back by `package:archive` with CRC checks (what older app versions used) and by the Rust extractor; missing source and full disk map to the right exceptions.
- `cargo codegen frb photos` re-run for the new bridge function.
- `cargo test` for `ente-live-photo` (16 passed) and the Live Photo tests of `ente-photos-frb` (5 passed); clippy with `-D warnings` on both, `cargo fmt --check`.
- `flutter test` for the Live Photo bridge, upload and download tests (83 passed); `dart format` and `flutter analyze` on the touched files. The full app test suite was not run.
- By hand: new archives with upper-case, missing and multi-dot extensions decode to identical bytes in web's `decodeLivePhoto` (JSZip 3.10.2), the Go CLI's `UnpackLive`, `package:archive` 3.6.1 and 4.0.9, and `unzip -t`.
- By hand: `prepareLivePhotoForUpload` with a faked photo library gives the expected image and video hash, and leaves no archive or exported video behind when the disk fills partway or the image is missing.
- By hand: a 4.4 GB video part gives a valid zip64 archive using 13 MB of memory (checked with `unzip -t`).

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
