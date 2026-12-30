import "dart:io";

import "package:flutter_test/flutter_test.dart";
import "package:path/path.dart";
import "package:photos/module/download/file.dart";
import "package:photos/utils/share_util.dart";
import "package:receive_sharing_intent/receive_sharing_intent.dart";

import "../ui/account/accounts_test_support.dart";

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late Directory source;

  setUpAll(() => initializeAccountsTest(FakeAccountsClient()));

  setUp(() {
    source = Directory.systemTemp.createTempSync("share-util-test");
    addTearDown(() => source.deleteSync(recursive: true));
  });

  for (final keepOriginals in [false, true]) {
    test(
      "shared media is ${keepOriginals ? "copied" : "moved"} into the app",
      () async {
        final original = File(join(source.path, "IMG_20260102_030405.jpg"))
          ..writeAsStringSync("photo");

        final file = (await convertIncomingSharedMediaToFile(
          [SharedMediaFile(path: original.path, type: SharedMediaType.image)],
          1,
          keepOriginals: keepOriginals,
        )).single;

        expect(File(getSharedMediaFilePath(file)).readAsStringSync(), "photo");
        expect(file.title, "IMG_20260102_030405.jpg");
        expect(original.existsSync(), keepOriginals);
      },
    );
  }
}
