import "dart:io";

import "package:photos/src/rust/api/live_photo_api.dart" as rust;
import "package:photos/utils/device_storage_error.dart";

class LivePhotoArchivePart {
  const LivePhotoArchivePart({required this.fileName, required this.file});

  final String fileName;
  final File file;
}

typedef ExtractedLivePhotoArchive = ({
  LivePhotoArchivePart image,
  LivePhotoArchivePart video,
});

Future<void> createLivePhotoArchive({
  required String archivePath,
  required String imagePath,
  required String videoPath,
}) async {
  try {
    await rust.createLivePhotoArchive(
      archivePath: archivePath,
      imagePath: imagePath,
      videoPath: videoPath,
    );
  } on rust.LivePhotoArchiveError_StorageFull {
    throw const DeviceStorageFullException();
  } on rust.LivePhotoArchiveError_Other catch (error) {
    // Sync ignores file system errors: the foreground app can delete temporary
    // files under a background upload.
    throw FileSystemException(error.message, archivePath);
  }
}

Future<ExtractedLivePhotoArchive> extractLivePhotoArchive({
  required File archiveFile,
  required Directory outputDirectory,
}) async {
  try {
    final files = await rust.extractLivePhotoArchive(
      archivePath: archiveFile.path,
      outputDirectory: outputDirectory.path,
    );
    return (
      image: LivePhotoArchivePart(
        fileName: files.image.fileName,
        file: File(files.image.filePath),
      ),
      video: LivePhotoArchivePart(
        fileName: files.video.fileName,
        file: File(files.video.filePath),
      ),
    );
  } on rust.LivePhotoArchiveError_StorageFull {
    throw const DeviceStorageFullException();
  } on rust.LivePhotoArchiveError_Format catch (error) {
    throw FormatException(error.message);
  }
}
