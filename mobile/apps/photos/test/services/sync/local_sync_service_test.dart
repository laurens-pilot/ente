import "dart:async";
import "dart:io";

import "package:dio/dio.dart";
import "package:flutter/services.dart";
import "package:flutter_test/flutter_test.dart";
import "package:package_info_plus/package_info_plus.dart";
import "package:path_provider_platform_interface/path_provider_platform_interface.dart";
import "package:photos/core/configuration.dart";
import "package:photos/core/event_bus.dart";
import "package:photos/db/device_files_db.dart";
import "package:photos/db/file_updation_db.dart";
import "package:photos/db/files_db.dart";
import "package:photos/events/local_photos_updated_event.dart";
import "package:photos/service_locator.dart";
import "package:photos/services/app_lifecycle_service.dart";
import "package:photos/services/permission/service.dart";
import "package:photos/services/sync/local_sync_service.dart";
import "package:photos/src/rust/frb_generated.dart";
import "package:shared_preferences/shared_preferences.dart";
import "package:worker_pool/worker_pool.dart";

const _me = 1;
const _someoneElse = 2;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final files = FilesDB.instance;
  final sync = LocalSyncService.instance;
  final events = <LocalPhotosUpdatedEvent>[];
  late _PhotoLibrary library;
  late SharedPreferences prefs;
  late Directory directory;
  late PathProviderPlatform previousPathProvider;

  // Photos are listed when their date is on or after the last sync.
  final lastSync = DateTime.now().subtract(const Duration(hours: 1));

  setUpAll(() async {
    EntePhotosRust.initMock(api: _PhotosRustApi());
    directory = await Directory.systemTemp.createTemp("local_sync_service_");
    previousPathProvider = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _PathProvider(directory.path);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(
          const MethodChannel("com.fluttercandies/photo_manager"),
          (call) => library.handle(call),
        );
    SharedPreferences.setMockInitialValues({
      "remote_flags": "{}",
      "ls.internal_user_disabled": true,
      Configuration.userIDKey: _me,
      PermissionService.kHasGrantedPermissionsKey: true,
    });
    prefs = await SharedPreferences.getInstance();
    ServiceLocator.instance.init(
      prefs,
      Dio(),
      Dio(),
      Dio(),
      PackageInfo(
        appName: "test",
        packageName: "test",
        version: "1",
        buildNumber: "1",
      ),
    );
    try {
      await Configuration.instance.init(prefs);
    } on MissingPluginException catch (_) {}
    await WorkerPool.shared.start();
    AppLifecycleService.instance.init(prefs);
    AppLifecycleService.instance.onAppInForeground("test");
    library = _PhotoLibrary();
    await sync.init(prefs);
    Bus.instance.on<LocalPhotosUpdatedEvent>().listen(events.add);
  });

  setUp(() async {
    library = _PhotoLibrary();
    await files.clearTable();
    await FileUpdationDB.instance.clearTable();
    await prefs.setBool(LocalSyncService.kHasCompletedFirstImportKey, true);
    await prefs.setInt(
      LocalSyncService.kDbUpdationTimeKey,
      lastSync.microsecondsSinceEpoch,
    );
    await pumpEventQueue();
    events.clear();
  });

  tearDownAll(() async {
    await WorkerPool.shared.stop();
    await (await files.sqliteAsyncDB).close();
    await (await FileUpdationDB.instance.database).close();
    PathProviderPlatform.instance = previousPathProvider;
    await directory.delete(recursive: true);
  });

  // Rows are (owner, uploaded file, collection). This one is a photo that still
  // has to be backed up.
  const pending = (null, -1, -1);

  Future<void> addRow(String localID, (int?, int, int) row) async {
    final db = await files.sqliteAsyncDB;
    await db.execute(
      '''
      INSERT INTO ${FilesDB.filesTable}
        (${FilesDB.columnLocalID}, ${FilesDB.columnOwnerID},
         ${FilesDB.columnUploadedFileID}, ${FilesDB.columnCollectionID},
         ${FilesDB.columnTitle}, ${FilesDB.columnCreationTime},
         ${FilesDB.columnModificationTime})
      VALUES (?, ?, ?, ?, 'photo.jpg', 1, 1)
      ''',
      [localID, row.$1, row.$2, row.$3],
    );
  }

  Future<List<(int?, int, int)>> rowsOf(String localID) async {
    final db = await files.sqliteAsyncDB;
    final rows = await db.getAll(
      'SELECT * FROM ${FilesDB.filesTable} '
      'WHERE ${FilesDB.columnLocalID} = ? ORDER BY ${FilesDB.columnGeneratedID}',
      [localID],
    );
    return [
      for (final row in rows)
        (
          row[FilesDB.columnOwnerID] as int?,
          row[FilesDB.columnUploadedFileID] as int,
          row[FilesDB.columnCollectionID] as int,
        ),
    ];
  }

  Future<Set<String>> queuedForUpdateCheck() async => {
    ...await FileUpdationDB.instance.getLocalIDsForPotentialReUpload(
      10000,
      FileUpdationDB.modificationTimeUpdated,
    ),
  };

  int syncedUntil() => prefs.getInt(LocalSyncService.kDbUpdationTimeKey)!;

  test("finding nothing only moves the sync time", () async {
    library.add("old", at: lastSync.subtract(const Duration(days: 1)));
    final before = DateTime.now().microsecondsSinceEpoch;

    await sync.sync();
    await pumpEventQueue();

    expect(await rowsOf("old"), isEmpty);
    expect(events, isEmpty);
    expect(syncedUntil(), greaterThanOrEqualTo(before));
  });

  test("adds every photo this account does not have yet", () async {
    const kinds = [
      <(int?, int, int)>[],
      [(_someoneElse, 1, 5)],
      [pending],
      [(null, -1, 6)],
      [(_me, 1, 7)],
      [(_me, 1, 7), (_me, 1, 8)],
      [(_someoneElse, 1, 5), (_me, 2, 7)],
    ];
    // Enough photos for several lookups, with every kind of row in each.
    const count = 2100;
    final expected = <String, List<(int?, int, int)>>{};
    final known = <String>{};
    for (var i = 0; i < count; i++) {
      final id = "photo-$i/L0/001";
      library.add(id, album: "album${i % 3}");
      final rows = [
        for (final (ownerID, uploadedFileID, collectionID)
            in kinds[i % kinds.length])
          (
            ownerID,
            uploadedFileID == -1 ? -1 : 10 * i + uploadedFileID,
            collectionID,
          ),
      ];
      for (final row in rows) {
        await addRow(id, row);
      }
      if (rows.any((row) => row.$1 != _someoneElse)) known.add(id);
      expected[id] = [...rows, if (!known.contains(id)) pending];
    }

    Future<void> expectRows() async {
      for (final MapEntry(key: id, value: rows) in expected.entries) {
        expect(await rowsOf(id), rows, reason: id);
      }
    }

    await sync.sync();
    await pumpEventQueue();
    await expectRows();
    expect(await queuedForUpdateCheck(), known);
    expect(events.single, isNot(isA<LocalPhotosAddedEvent>()));
    expect(events.single.updatedFiles, hasLength(count));

    // The device reports the same photos again: all are known now.
    await prefs.setInt(
      LocalSyncService.kDbUpdationTimeKey,
      lastSync.microsecondsSinceEpoch,
    );
    await sync.sync();
    await expectRows();
  });

  test("a new photo in several albums gets one row", () async {
    library.add("new", album: "Camera");
    library.add("new", album: "Trip");

    await sync.sync();
    await pumpEventQueue();

    expect(await rowsOf("new"), [pending]);
    expect(await files.getDevicePathIDToLocalIDMap(), {
      "Camera": {"new"},
      "Trip": {"new"},
    });
    final event = events.single as LocalPhotosAddedEvent;
    expect(event.updatedFiles.single.localID, "new");
    expect(await queuedForUpdateCheck(), isEmpty);
  });

  test("an edited photo is checked for changes, not added", () async {
    await addRow("edited", (_me, 10, 7));
    library.add("edited");

    await sync.sync();
    await pumpEventQueue();

    expect(await rowsOf("edited"), [(_me, 10, 7)]);
    expect(await queuedForUpdateCheck(), {"edited"});
    expect(events.single, isNot(isA<LocalPhotosAddedEvent>()));
  });

  test("a photo taken while a sync runs is added by the next one", () async {
    library.add("first");
    library.onCall = (method) async {
      if (method != "getAssetListPaged") return;
      library.onCall = null;
      // Photo dates have whole seconds, so take it well inside the sync.
      await Future<void>.delayed(const Duration(milliseconds: 1100));
      library.add("second", at: DateTime.now());
      await Future<void>.delayed(const Duration(milliseconds: 1100));
    };

    await sync.sync();
    expect(await rowsOf("first"), [pending]);
    expect(await rowsOf("second"), isEmpty);

    await sync.sync();
    expect(await rowsOf("first"), [pending]);
    expect(await rowsOf("second"), [pending]);
  });

  test("a download is not added twice, before or during a sync", () async {
    Future<void> download(String localID, int uploadedFileID) =>
        sync.getLock().synchronized(() async {
          library.add(localID, at: DateTime.now());
          await pumpEventQueue();
          // A sync that already started must be done with its own photos.
          if (localID == "during") expect(await rowsOf("new"), [pending]);
          await addRow(localID, (_me, uploadedFileID, 7));
        });

    library.add("new");
    late Future<void> during;
    library.onCall = (method) async {
      if (method != "getAssetListPaged") return;
      library.onCall = null;
      during = download("during", 11);
    };
    final before = download("before", 10);
    await sync.sync();
    await before;
    await during;
    expect(await rowsOf("before"), [(_me, 10, 7)]);
    expect(await rowsOf("during"), [(_me, 11, 7)]);

    await sync.sync();
    expect(await rowsOf("before"), [(_me, 10, 7)]);
    expect(await rowsOf("during"), [(_me, 11, 7)]);
    expect(await rowsOf("new"), [pending]);
  });

  test("rows that change while photos are listed are respected", () async {
    await addRow("removed", (_me, 10, 7));
    library.add("removed");
    library.add("inserted");
    library.onCall = (method) async {
      if (method != "getAssetListPaged") return;
      library.onCall = null;
      await addRow("inserted", (_me, 11, 7));
      final db = await files.sqliteAsyncDB;
      await db.execute(
        'DELETE FROM ${FilesDB.filesTable} '
        'WHERE ${FilesDB.columnUploadedFileID} = 10',
      );
    };

    await sync.sync();

    // It is on the device but no longer in Ente, so it needs a backup.
    expect(await rowsOf("removed"), [pending]);
    expect(await rowsOf("inserted"), [(_me, 11, 7)]);
  });

  test("the first import keeps the rows that are already there", () async {
    await prefs.remove(LocalSyncService.kDbUpdationTimeKey);
    await addRow("mine", (_me, 10, 7));
    await addRow("theirs", (_someoneElse, 11, 5));
    // Midnight on 1 January belongs to two of the yearly steps.
    for (final id in ["mine", "theirs", "new"]) {
      library.add(id, at: DateTime(2020));
    }

    await sync.sync();

    expect(await rowsOf("mine"), [(_me, 10, 7)]);
    expect(await rowsOf("theirs"), [(_someoneElse, 11, 5), pending]);
    expect(await rowsOf("new"), [pending]);
    expect(await queuedForUpdateCheck(), {"mine"});
  });

  test("looks up the same IDs as reading all of them", () async {
    for (var i = 0; i < 1200; i++) {
      switch (i % 4) {
        case 0:
          await addRow("$i", (_me, i, 1));
        case 1:
          await addRow("$i", pending);
        case 2:
          await addRow("$i", (_someoneElse, i, 2));
      }
    }
    final all = await files.getExistingLocalFileIDs(_me);
    expect(all, hasLength(600));
    for (final count in [0, 1, 499, 500, 501, 1000, 1300]) {
      final ids = [for (var i = 0; i < count; i++) "$i"];
      expect(
        await files.getExistingLocalFileIDsAmong(ids, _me),
        all.intersection(ids.toSet()),
        reason: "$count IDs",
      );
    }
  });
}

/// Answers photo_manager's calls the way a device does: albums and photos
/// changed inside the requested time range.
class _PhotoLibrary {
  final _albums = <String, Map<String, int>>{};
  Future<void> Function(String method)? onCall;

  void add(String localID, {String album = "Camera", DateTime? at}) {
    final time = at ?? DateTime.now().subtract(const Duration(minutes: 30));
    (_albums[album] ??= {})[localID] = time.millisecondsSinceEpoch ~/ 1000;
  }

  Future<Object?> handle(MethodCall call) async {
    switch (call.method) {
      case "getAssetPathList":
        return {
          "data": [
            for (final album in _albums.keys)
              if (_changed(album, call).isNotEmpty)
                {"id": album, "name": album, "isAll": false},
          ],
        };
      case "getAssetListPaged":
        final arguments = call.arguments as Map;
        final size = arguments["size"] as int;
        final photos = _changed(
          arguments["id"] as String,
          call,
        ).skip((arguments["page"] as int) * size).take(size).toList();
        await onCall?.call(call.method);
        return {
          "data": [
            for (final photo in photos)
              {
                "id": photo.key,
                "type": 1,
                "width": 4000,
                "height": 3000,
                "duration": 0,
                "createDt": photo.value,
                "modifiedDt": photo.value,
                "title": "${photo.key.hashCode}.jpg",
              },
          ],
        };
      default:
        return null;
    }
  }

  Iterable<MapEntry<String, int>> _changed(String album, MethodCall call) {
    final option = (call.arguments as Map)["option"] as Map;
    final range = (option["child"] as Map)["updateDate"] as Map;
    return _albums[album]!.entries.where(
      (photo) =>
          photo.value >= (range["min"] as int) ~/ 1000 &&
          photo.value <= (range["max"] as int) ~/ 1000,
    );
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
