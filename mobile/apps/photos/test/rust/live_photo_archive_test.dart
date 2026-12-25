import "dart:io";

import "package:archive/archive.dart";
import "package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart";
import "package:flutter_test/flutter_test.dart";
import "package:photos/module/live_photo/archive.dart";
import "package:photos/src/rust/frb_generated.dart";
import "package:photos/utils/device_storage_error.dart";

void main() {
  final library = Platform.environment["ENTE_PHOTOS_FRB_LIBRARY"] ?? "";

  group(
    "Live Photo archive Rust bridge",
    () {
      setUpAll(
        () =>
            EntePhotosRust.init(externalLibrary: ExternalLibrary.open(library)),
      );

      test("extracts a Live Photo", () async {
        final directory = await Directory.systemTemp.createTemp(
          "live_photo_archive_",
        );
        addTearDown(() => directory.delete(recursive: true));

        final archiveFile = File("${directory.path}/live-photo.zip");
        await archiveFile.writeAsBytes(
          ZipEncoder().encode(
            Archive()
              ..addFile(ArchiveFile("image.jpg", 3, [1, 2, 3]))
              ..addFile(ArchiveFile("video.mov", 3, [4, 5, 6])),
          ),
        );
        final output = await Directory("${directory.path}/output").create();

        final files = await extractLivePhotoArchive(
          archiveFile: archiveFile,
          outputDirectory: output,
        );

        expect(files.image.fileName, "image.jpg");
        expect(files.video.fileName, "video.mov");
        expect(await files.image.file.readAsBytes(), [1, 2, 3]);
        expect(await files.video.file.readAsBytes(), [4, 5, 6]);
      });

      for (final (imageName, videoName, entryNames) in [
        ("IMG_1.HEIC", "IMG_1.MOV", ["image.HEIC", "video.MOV"]),
        ("a.b.jpg", "c.d.mp4", ["image.jpg", "video.mp4"]),
        ("photo", "clip", ["image", "video"]),
      ]) {
        test(
          "creates a stored archive from $imageName and $videoName",
          () async {
            final directory = await Directory.systemTemp.createTemp(
              "create_live_photo_archive_",
            );
            addTearDown(() => directory.delete(recursive: true));
            final image = File("${directory.path}/$imageName");
            final video = File("${directory.path}/$videoName");
            await image.writeAsBytes(List.filled(100000, 7));
            await video.writeAsBytes([4, 5, 6]);
            final archiveFile = File("${directory.path}/live-photo.elp");

            await createLivePhotoArchive(
              archivePath: archiveFile.path,
              imagePath: image.path,
              videoPath: video.path,
            );

            // Clients released before the Rust extractor read this with
            // package:archive.
            final archive = ZipDecoder().decodeBytes(
              await archiveFile.readAsBytes(),
              verify: true,
            );
            expect(archive.map((entry) => entry.name), entryNames);
            expect(archive.map((entry) => entry.isFile), everyElement(isTrue));
            expect(
              archive.map((entry) => entry.compression),
              everyElement(CompressionType.none),
            );
            expect(archive[0].content, await image.readAsBytes());
            expect(archive[1].content, await video.readAsBytes());

            final output = await Directory("${directory.path}/output").create();
            final files = await extractLivePhotoArchive(
              archiveFile: archiveFile,
              outputDirectory: output,
            );
            expect(files.image.fileName, entryNames[0]);
            expect(files.video.fileName, entryNames[1]);
            expect(
              await files.image.file.readAsBytes(),
              await image.readAsBytes(),
            );
            expect(
              await files.video.file.readAsBytes(),
              await video.readAsBytes(),
            );
          },
        );
      }

      test("reports a missing component as a file system error", () async {
        final directory = await Directory.systemTemp.createTemp(
          "missing_live_photo_component_",
        );
        addTearDown(() => directory.delete(recursive: true));
        final image = File("${directory.path}/image.jpg");
        await image.writeAsBytes([1, 2, 3]);

        await expectLater(
          createLivePhotoArchive(
            archivePath: "${directory.path}/live-photo.elp",
            imagePath: image.path,
            videoPath: "${directory.path}/missing.mov",
          ),
          throwsA(isA<FileSystemException>()),
        );
      });

      test("reports full storage while creating an archive", () async {
        final directory = await Directory.systemTemp.createTemp(
          "full_live_photo_archive_",
        );
        addTearDown(() => directory.delete(recursive: true));
        final image = File("${directory.path}/image.jpg");
        await image.writeAsBytes([1, 2, 3]);

        await expectLater(
          createLivePhotoArchive(
            archivePath: "/dev/full",
            imagePath: image.path,
            videoPath: image.path,
          ),
          throwsA(isA<DeviceStorageFullException>()),
        );
      }, skip: Platform.isLinux ? false : "Needs /dev/full");

      test("rejects an incomplete Live Photo without output", () async {
        final directory = await Directory.systemTemp.createTemp(
          "incomplete_live_photo_archive_",
        );
        addTearDown(() => directory.delete(recursive: true));

        final archiveFile = File("${directory.path}/live-photo.zip");
        await archiveFile.writeAsBytes(
          ZipEncoder().encode(
            Archive()..addFile(ArchiveFile("image.jpg", 3, [1, 2, 3])),
          ),
        );
        final output = await Directory("${directory.path}/output").create();

        await expectLater(
          extractLivePhotoArchive(
            archiveFile: archiveFile,
            outputDirectory: output,
          ),
          throwsA(isA<FormatException>()),
        );
        expect(await output.list().isEmpty, isTrue);
      });
    },
    skip: library.isEmpty
        ? "Set ENTE_PHOTOS_FRB_LIBRARY to run against Rust"
        : false,
  );
}
