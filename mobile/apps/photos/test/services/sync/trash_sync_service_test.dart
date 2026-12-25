import "dart:io";

import "package:dio/dio.dart";
import "package:flutter_secure_storage/flutter_secure_storage.dart";
import "package:flutter_test/flutter_test.dart";
import "package:path_provider_platform_interface/path_provider_platform_interface.dart";
import "package:photos/core/configuration.dart";
import "package:photos/db/files_db.dart";
import "package:photos/gateways/trash/models/trash_item_request.dart";
import "package:photos/gateways/trash/trash_gateway.dart";
import "package:photos/models/api/collection/user.dart";
import "package:photos/models/collection/collection.dart";
import "package:photos/models/file/file.dart";
import "package:photos/models/file/file_type.dart";
import "package:photos/services/collections_service.dart";
import "package:photos/services/sync/trash_sync_service.dart";
import "package:photos/src/rust/frb_generated.dart";
import "package:shared_preferences/shared_preferences.dart";

const _userID = 7;
const _friendID = 8;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final files = FilesDB.instance;
  final collections = CollectionsService.instance;
  late Directory directory;
  late PathProviderPlatform previousPathProvider;
  late SharedPreferences prefs;

  setUpAll(() async {
    EntePhotosRust.initMock(api: _PhotosRustApi());
    directory = await Directory.systemTemp.createTemp("trash_sync_");
    previousPathProvider = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _PathProvider(directory.path);
    FlutterSecureStorage.setMockInitialValues({});
    SharedPreferences.setMockInitialValues({Configuration.userIDKey: _userID});
    prefs = await SharedPreferences.getInstance();
    await Configuration.instance.init(prefs);
  });

  tearDownAll(() async {
    collections.clearCache();
    await (await files.sqliteAsyncDB).close();
    PathProviderPlatform.instance = previousPathProvider;
    await directory.delete(recursive: true);
  });

  test(
    "own photos of a friend's album are trashed from the lowest own album",
    () async {
      for (final (id, owner) in [
        (5, _friendID),
        (10, _userID),
        (20, _userID),
        (30, _userID),
        (40, _friendID),
      ]) {
        collections.collectionIDToCollections[id] = _album(id, owner);
      }
      await files.insertMultiple([
        for (final (fileID, collectionID) in [
          (1, 30),
          (1, 40),
          (1, 5),
          (1, 20),
          (1, 10),
          (2, 30),
          (2, 20),
          (2, 40),
          (3, 40),
          (4, 40),
          (4, 30),
        ])
          _file(fileID, collectionID),
      ]);
      final gateway = _Gateway();

      await TrashSyncService(prefs, gateway).trashFilesOnServer([
        TrashRequest(1, 40),
        TrashRequest(2, 40),
        TrashRequest(3, 40),
        TrashRequest(4, 30),
        TrashRequest(1, 40),
      ]);

      expect(gateway.trashed, [
        {"fileID": 1, "collectionID": 10},
        {"fileID": 2, "collectionID": 20},
        {"fileID": 4, "collectionID": 30},
      ]);
    },
  );
}

EnteFile _file(int uploadedFileID, int collectionID) => EnteFile()
  ..uploadedFileID = uploadedFileID
  ..collectionID = collectionID
  ..ownerID = _userID
  ..title = "photo.jpg"
  ..fileType = FileType.image
  ..creationTime = 100
  ..modificationTime = 100;

Collection _album(int id, int ownerID) => Collection(
  id,
  User(id: ownerID, email: "$ownerID@example.com"),
  null,
  null,
  "Album $id",
  null,
  null,
  CollectionType.album,
  CollectionAttributes(),
  [],
  [],
  1,
);

class _Gateway extends TrashGateway {
  _Gateway() : super(Dio());

  final trashed = <Map<String, dynamic>>[];

  @override
  Future<void> trashFiles(List<Map<String, dynamic>> items) async {
    trashed.addAll(items);
  }
}

class _PhotosRustApi extends Fake implements EntePhotosRustApi {
  @override
  int crateApiMetadataApiPhotoLocalTime({
    required int creationTime,
    String? localDateTime,
    required int utcOffsetSeconds,
  }) => creationTime;
}

class _PathProvider extends PathProviderPlatform {
  _PathProvider(this.path);

  final String path;

  @override
  Future<String?> getApplicationDocumentsPath() async => path;

  @override
  Future<String?> getApplicationSupportPath() async => path;

  @override
  Future<String?> getTemporaryPath() async => path;
}
