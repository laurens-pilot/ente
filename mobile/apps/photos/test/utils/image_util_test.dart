import "dart:io";
import "dart:typed_data";

import "package:flutter_test/flutter_test.dart";
import "package:image/image.dart" as img;
import "package:path/path.dart" as p;
import "package:photos/utils/image_util.dart";

void main() {
  group("getImageDimensions", () {
    late Directory tempDir;

    setUp(() async {
      tempDir = await Directory.systemTemp.createTemp("image_util_test");
    });

    tearDown(() => tempDir.delete(recursive: true));

    Future<String> write(Uint8List bytes) async {
      final file = File(p.join(tempDir.path, "image.jpg"));
      await file.writeAsBytes(bytes);
      return file.path;
    }

    for (var orientation = 1; orientation <= 8; orientation++) {
      test("applies EXIF orientation $orientation", () async {
        final bytes = _jpeg(orientation: orientation);
        final expected = orientation < 5
            ? (width: 40, height: 20)
            : (width: 20, height: 40);

        expect(
          await getImageDimensions(imagePath: await write(bytes)),
          expected,
        );
        expect(await getImageDimensions(imageBytes: bytes), expected);
      });
    }

    test("reads the size of a photo with missing pixels", () async {
      final bytes = _jpeg(orientation: 6);
      final path = await write(bytes.sublist(0, bytes.length - 10));

      expect(await getImageDimensions(imagePath: path), (
        width: 20,
        height: 40,
      ));
    });

    test("returns null for an unreadable file", () async {
      expect(
        await getImageDimensions(
          imagePath: await write(Uint8List.fromList("not an image".codeUnits)),
        ),
        isNull,
      );
      expect(
        await getImageDimensions(imagePath: await write(Uint8List(0))),
        isNull,
      );
      expect(
        await getImageDimensions(imagePath: p.join(tempDir.path, "missing")),
        isNull,
      );
    });
  });
}

Uint8List _jpeg({required int orientation}) {
  final image = img.Image(width: 40, height: 20);
  image.exif.imageIfd.orientation = orientation;
  return img.encodeJpg(image);
}
