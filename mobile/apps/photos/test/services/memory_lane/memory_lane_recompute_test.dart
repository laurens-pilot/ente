import "dart:convert";
import "dart:io";

import "package:dio/dio.dart";
import "package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart";
import "package:flutter_secure_storage/flutter_secure_storage.dart";
import "package:flutter_test/flutter_test.dart";
import "package:package_info_plus/package_info_plus.dart";
import "package:path_provider_platform_interface/path_provider_platform_interface.dart";
import "package:photos/core/configuration.dart";
import "package:photos/db/entities_db.dart";
import "package:photos/db/files_db.dart";
import "package:photos/db/ml/db.dart";
import "package:photos/gateways/entity/models/type.dart";
import "package:photos/models/api/collection/user.dart";
import "package:photos/models/collection/collection.dart";
import "package:photos/models/file/file.dart";
import "package:photos/models/file/file_type.dart";
import "package:photos/models/local_entity_data.dart";
import "package:photos/models/memory_lane/memory_lane_models.dart";
import "package:photos/models/metadata/common_keys.dart";
import "package:photos/models/ml/face/box.dart";
import "package:photos/models/ml/face/detection.dart";
import "package:photos/models/ml/face/face.dart";
import "package:photos/models/ml/face/landmark.dart";
import "package:photos/module/download/thumbnail.dart";
import "package:photos/service_locator.dart";
import "package:photos/services/collections_service.dart";
import "package:photos/services/machine_learning/face_ml/person/person_service.dart";
import "package:photos/services/machine_learning/ml_result.dart";
import "package:photos/services/memory_lane/memory_lane_cache_service.dart";
import "package:photos/services/memory_lane/memory_lane_service.dart";
import "package:photos/services/search_service.dart";
import "package:photos/src/rust/frb_generated.dart";
import "package:shared_preferences/shared_preferences.dart";
import "package:worker_pool/worker_pool.dart";

const _userID = 7;
const _album = 10;
const _otherAlbum = 5;
const _hiddenAlbum = 99;

// New for every test: the service remembers forced calculations by ID.
var _person = "";
var _cluster = "";

void main() {
  final library = Platform.environment["ENTE_PHOTOS_FRB_LIBRARY"] ?? "";
  final skip = library.isEmpty
      ? "Set ENTE_PHOTOS_FRB_LIBRARY to run against Rust"
      : false;
  final files = FilesDB.instance;
  final faces = MLDataDB.instance;
  final cache = MemoryLaneCacheService.instance;
  late final service = MemoryLaneService.instance;
  late Directory directory;
  late PathProviderPlatform previousPathProvider;

  setUpAll(() async {
    if (library.isEmpty) return;
    TestWidgetsFlutterBinding.ensureInitialized();
    await EntePhotosRust.init(externalLibrary: ExternalLibrary.open(library));
    directory = await Directory.systemTemp.createTemp("memory_lane_");
    previousPathProvider = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _PathProvider(directory.path);
    FlutterSecureStorage.setMockInitialValues({});
    SharedPreferences.setMockInitialValues({
      Configuration.userIDKey: _userID,
      "remote_flags": jsonEncode({"faceSearchEnabled": true}),
    });
    final preferences = await SharedPreferences.getInstance();
    ServiceLocator.instance.init(
      preferences,
      Dio(),
      Dio(),
      Dio(),
      PackageInfo(
        appName: "Photos",
        packageName: "photos",
        version: "1.0.0",
        buildNumber: "1",
      ),
    );
    await Configuration.instance.init(preferences);
    PersonService.init(entityService, faces, preferences);
    CollectionsService.instance.collectionIDToCollections[_hiddenAlbum] =
        _hiddenCollection();
    await WorkerPool.shared.start(workers: 1);
  });

  tearDownAll(() async {
    if (library.isEmpty) return;
    CollectionsService.instance.clearCache();
    await (await files.sqliteAsyncDB).close();
    PathProviderPlatform.instance = previousPathProvider;
    await directory.delete(recursive: true);
  });

  Future<void> execute(
    String sql, [
    List<Object?> parameters = const [],
  ]) async => (await files.sqliteAsyncDB).execute(sql, parameters);

  Future<void> savePerson({String? birthDate, bool isIgnored = false}) =>
      files.upsertEntities([
        LocalEntityData(
          id: _person,
          type: EntityType.cgroup,
          data: jsonEncode({
            "name": isIgnored ? "(ignored)" : "Name",
            "assigned": <Object>[],
            "birthDate": birthDate,
            "isHidden": isIgnored,
          }),
          ownerID: _userID,
          updatedAt: 1,
        ),
      ]);

  Future<void> saveFaces(Iterable<Face> detected) =>
      faces.bulkInsertFaces(detected.toList());

  Future<void> assign(String clusterID, Iterable<int> fileIDs) =>
      faces.updateFaceIdToClusterId({
        for (final id in fileIDs) _faceID(id): clusterID,
      });

  setUp(() async {
    if (library.isEmpty) return;
    final id = DateTime.now().microsecondsSinceEpoch;
    _person = "person-$id";
    _cluster = "cluster-$id";
    await files.clearTable();
    await (await faces.store).clearAll();
    await cache.clear();
    await cache.ensureComputeLogVersion(5);
    SearchService.instance.invalidateFileCaches();
    // Six photos a year in three years, and a video.
    final photos = [
      for (var year = 0; year < 3; year++)
        for (var i = 0; i < 6; i++) _file(100 * year + i + 1, year: year),
    ];
    await files.insertMultiple([
      ...photos,
      _file(500, year: 1, fileType: FileType.video),
    ]);
    final ids = [for (final photo in photos) photo.uploadedFileID!, 500];
    await saveFaces([for (final id in ids) _face(id, score: 0.8 + id / 5000)]);
    // The crops of a timeline are made from the original photos. Pretend that
    // this has happened.
    for (final id in [...ids, 7, 8]) {
      final crop = cachedFaceCropPath(_faceID(id), false);
      await crop.create(recursive: true);
      await crop.writeAsBytes([1]);
    }
    await assign("assigned", ids);
    await faces.bulkAssignClusterToPersonID({"assigned": _person});
    await savePerson();
  });

  Future<void> makeOlder(Duration age) async {
    final json = (await cache.getCache()).toJson();
    final time = DateTime.now().microsecondsSinceEpoch - age.inMicroseconds;
    for (final timeline in (json["people"] as Map).values) {
      timeline["updatedAt"] = time;
    }
    for (final entry in (json["computeLog"] as Map).values) {
      entry["lastComputed"] = time;
    }
    await cache.replaceAll(_payload(json));
  }

  Future<void> waitUntilIdle() async {
    while (service.hasPendingRequests) {
      await Future<void>.delayed(const Duration(milliseconds: 1));
    }
  }

  /// What a launch does for one person, [age] after the previous one.
  /// Returns whether the timeline was calculated again.
  Future<bool> launch({
    String? id,
    Duration age = const Duration(hours: 3),
    bool force = false,
  }) async {
    id ??= _person;
    await makeOlder(age);
    final before = (await cache.getTimeline(id))?.updatedAtMicros;
    service.schedulePersonRecompute(
      id,
      isCluster: id == _cluster,
      force: force,
    );
    await waitUntilIdle();
    return (await cache.getTimeline(id))?.updatedAtMicros != before;
  }

  Future<List<String>> timeline([String? id]) async => [
    for (final entry in (await cache.getTimeline(id ?? _person))!.entries)
      "${entry.faceId} ${entry.creationTimeMicros} ${entry.year}",
  ];

  /// The next launch calculates again because of [change], and the one after
  /// that does not. Both end with the timeline that a forced calculation gives.
  Future<void> expectNoticed(
    Future<void> Function() change, {
    String? id,
  }) async {
    await launch(id: id);
    expect(await launch(id: id), isFalse, reason: "nothing changed yet");
    await change();
    SearchService.instance.invalidateFileCaches();
    expect(await launch(id: id), isTrue, reason: "changed");
    expect(await launch(id: id), isFalse, reason: "nothing changed since");
    final kept = await timeline(id);
    expect(await launch(id: id, force: true), isTrue);
    expect(kept, await timeline(id));
  }

  group("a launch", skip: skip, () {
    test("keeps the timeline if nothing changed", () async {
      expect(await launch(), isTrue);
      final first = await timeline();
      expect(first, hasLength(12));
      expect(await launch(), isFalse);
      expect(await launch(age: const Duration(days: 13)), isFalse);
      expect(await timeline(), first);
    });

    test("calculates again now and then without a reason", () async {
      await launch();
      expect(await launch(age: const Duration(days: 14)), isTrue);
      expect(await launch(), isFalse);
    });

    test("always calculates again if forced", () async {
      await launch();
      expect(await launch(force: true), isTrue);
      expect(await launch(force: true), isTrue);
    });

    test("ignores changes that a timeline does not depend on", () async {
      await launch();
      await execute(
        "UPDATE files SET title = 'renamed.jpg', updation_time = 5, "
        "pub_mmd_encoded_json = '{\"caption\":\"New\"}', pub_mmd_ver = 9",
      );
      await files.insertMultiple([_file(1, collectionID: _otherAlbum)]);
      expect(await launch(), isFalse);
      final kept = await timeline();
      await launch(force: true);
      expect(await timeline(), kept);
    });
  });

  group("a launch notices", skip: skip, () {
    final changes = <String, Future<void> Function()>{
      "an edited date": () async {
        await files.updateUploadedFileAcrossCollections(
          _file(1, year: 0, editedYear: 2),
        );
      },
      "a new local date": () => execute(
        "UPDATE files SET local_datetime = local_datetime + 1 "
        "WHERE uploaded_file_id = 1",
      ),
      "a date that is gone": () => execute(
        "UPDATE files SET creation_time = 0 WHERE uploaded_file_id = 1",
      ),
      "a photo that became a video": () =>
          execute("UPDATE files SET file_type = 1 WHERE uploaded_file_id = 1"),
      "a video that became a photo": () => execute(
        "UPDATE files SET file_type = 0 WHERE uploaded_file_id = 500",
      ),
      "a deleted photo": () => files.deleteMultipleUploadedFiles([1]),
      "a hidden photo": () =>
          files.insertMultiple([_file(1, collectionID: _hiddenAlbum)]),
      "a new face": () async {
        await files.insertMultiple([_file(7, year: 0)]);
        await saveFaces([_face(7, score: 0.99)]);
        await assign("assigned", [7]);
      },
      "a removed face": () =>
          faces.removeFaceIdToClusterId({_faceID(1): "assigned"}),
      "a birth date": () => savePerson(birthDate: "2017-06-01"),
      "a person without photos": () =>
          files.deleteMultipleUploadedFiles([for (var i = 0; i < 600; i++) i]),
    };
    for (final MapEntry(key: name, value: change) in changes.entries) {
      test(name, () => expectNoticed(change));
    }

    test("a photo that is shown again", () async {
      await files.insertMultiple([_file(1, collectionID: _hiddenAlbum)]);
      await expectNoticed(
        () => files.deleteFilesFromCollection(_hiddenAlbum, [1]),
      );
    });

    test("a photo that is back", () async {
      await files.deleteMultipleUploadedFiles([1]);
      await expectNoticed(() => files.insertMultiple([_file(1)]));
    });

    test("a detection result that arrives after its face", () async {
      await files.insertMultiple([_file(7, year: 0), _file(8, year: 0)]);
      await assign("assigned", [7, 8]);
      await saveFaces([_face(8, score: 0.98)]);
      await expectNoticed(() => saveFaces([_face(7, score: 0.99)]));
      expect((await timeline()).join(), contains(_faceID(7)));
    });

    test("only the row that counts", () async {
      await files.insertMultiple([_file(1, collectionID: _otherAlbum)]);
      await launch();
      await execute(
        "UPDATE files SET local_datetime = local_datetime + 1 "
        "WHERE uploaded_file_id = 1 AND collection_id = $_album",
      );
      expect(await launch(), isFalse);
      final kept = await timeline();
      expect(await launch(force: true), isTrue);
      expect(await timeline(), kept);
    });

    test("a change of the row that counts", () async {
      // The same photo in two albums, synced in different time zones.
      const hour = 3600 * 1000000;
      Future<void> shift(int collectionID) => execute(
        "UPDATE files SET local_datetime = local_datetime + $hour "
        "WHERE uploaded_file_id = 1 AND collection_id = $collectionID",
      );
      await files.insertMultiple([_file(1, collectionID: _otherAlbum)]);
      await expectNoticed(() => shift(_otherAlbum));
    });

    test("that a person is no longer ignored", () async {
      await launch();
      await savePerson(isIgnored: true);
      await launch();
      expect(await cache.getTimeline(_person), isNull);
      await savePerson();
      expect(await launch(), isTrue);
      expect(await timeline(), hasLength(12));
    });

    test("a change in a cluster without a name", () async {
      await assign(_cluster, [
        for (var i = 0; i < 3; i++) ...[
          100 * i + 1,
          100 * i + 2,
          100 * i + 3,
          100 * i + 4,
        ],
      ]);
      await expectNoticed(
        () => execute(
          "UPDATE files SET local_datetime = local_datetime + 1 "
          "WHERE uploaded_file_id = 1",
        ),
        id: _cluster,
      );
      expect(await timeline(_cluster), hasLength(12));
    });
  });

  group("the stored state", skip: skip, () {
    Map<String, dynamic> withoutInputs(MemoryLaneCachePayload payload) {
      final json = jsonDecode(payload.toEncodedJson()) as Map<String, dynamic>;
      for (final entry in (json["computeLog"] as Map).values) {
        expect((entry as Map).remove("inputsFingerprint"), isNotNull);
      }
      return json;
    }

    test("of an older version is calculated again once", () async {
      await launch();
      await cache.replaceAll(_payload(withoutInputs(await cache.getCache())));
      expect(await launch(), isTrue);
      expect(await launch(), isFalse);
    });

    test("survives a restart", () async {
      await files.insertMultiple([_file(7, year: 0)]);
      await assign("assigned", [7]);
      await launch();
      final entry = await cache.getComputeLogEntry(_person);
      expect(entry!.facesWithoutDetails, [_faceID(7)]);
      final file = File("${directory.path}/faces_timeline/cache.json");
      final restored = _payload(jsonDecode(await file.readAsString()));
      expect(
        restored.toEncodedJson(),
        (await cache.getCache()).toEncodedJson(),
      );
      await cache.replaceAll(restored);
      expect(await launch(), isFalse);
    });

    test("does not change if the calculation fails", () async {
      await launch();
      final before = await cache.getCache();
      await execute(
        "UPDATE files SET file_type = 'unreadable' WHERE uploaded_file_id = 1",
      );
      expect(await launch(), isFalse);
      final after = await cache.getCache();
      expect(await timeline(), hasLength(12));
      expect(
        after.computeLog[_person]!.inputsFingerprint,
        before.computeLog[_person]!.inputsFingerprint,
      );
      await execute(
        "UPDATE files SET file_type = 1 WHERE uploaded_file_id = 1",
      );
      expect(await launch(), isTrue);
    });

    test("is only written by the calculation that is still wanted", () async {
      await launch();
      await makeOlder(const Duration(days: 20));
      final before = (await cache.getCache()).toEncodedJson();
      service.schedulePersonRecompute(_person);
      await savePerson(isIgnored: true);
      service.schedulePersonRecompute(_person, force: true);
      await waitUntilIdle();
      final after = await cache.getCache();
      expect(before, contains(_person));
      expect(after.timelines, isEmpty);
      expect(after.computeLog, isEmpty);
    });

    test("is not trusted until all local dates are filled in", () async {
      Future<void> reopen() async {
        await (await files.sqliteAsyncDB).close();
        // ignore: invalid_use_of_protected_member
        files.resetDatabaseFuture();
      }

      await launch();
      await execute(
        "UPDATE files SET local_datetime = NULL WHERE uploaded_file_id = 1",
      );
      await reopen();
      expect(await launch(), isTrue);
      expect(
        (await cache.getComputeLogEntry(_person))!.inputsFingerprint,
        isNull,
      );
      expect(await launch(), isTrue);
      await files.backfillLocalDateTimes();
      expect(await launch(), isTrue);
      expect(await launch(), isFalse);
    });
  });

  test("starting the service only recalculates who changed", () async {
    await assign(_cluster, [1, 2, 3, 4, 101, 102, 103, 104]);
    await launch();
    await launch(id: _cluster);
    await execute(
      "UPDATE files SET local_datetime = local_datetime + 1 "
      "WHERE uploaded_file_id = 201",
    );
    await makeOlder(const Duration(hours: 3));
    final before = await cache.getCache();
    await service.init();
    await waitUntilIdle();
    final after = await cache.getCache();
    int updated(MemoryLaneCachePayload payload, String id) =>
        payload.timelines[id]!.updatedAtMicros;
    expect(updated(after, _person), isNot(updated(before, _person)));
    expect(updated(after, _cluster), updated(before, _cluster));
  }, skip: skip);
}

MemoryLaneCachePayload _payload(Object? json) =>
    MemoryLaneCachePayload.fromJson(
      jsonDecode(jsonEncode(json)) as Map<String, dynamic>,
    );

String _faceID(int fileID) => "${fileID}_1_2_3_4";

Face _face(int fileID, {required double score}) => Face(
  _faceID(fileID),
  fileID,
  List.filled(192, 0.1),
  score,
  Detection(
    box: FaceBox(x: 0.1, y: 0.1, width: 0.5, height: 0.5),
    landmarks: List.filled(5, Landmark(x: 0.3, y: 0.3)),
  ),
  100,
);

EnteFile _file(
  int id, {
  int? year,
  int? editedYear,
  int collectionID = _album,
  FileType fileType = FileType.image,
}) {
  int time(int year) =>
      DateTime.utc(2019 + year, 3, 1 + id % 100, 12).microsecondsSinceEpoch;
  return EnteFile()
    ..uploadedFileID = id
    ..collectionID = collectionID
    ..ownerID = _userID
    ..title = "$id.jpg"
    ..creationTime = time(year ?? id ~/ 100)
    ..modificationTime = 1
    ..fileType = fileType
    ..pubMmdVersion = 1
    ..pubMmdEncodedJson = jsonEncode({
      if (editedYear != null) "editedTime": time(editedYear),
    });
}

Collection _hiddenCollection() =>
    Collection(
        _hiddenAlbum,
        User(id: _userID, email: "me@example.com"),
        "key",
        "nonce",
        "Hidden",
        null,
        null,
        CollectionType.album,
        CollectionAttributes(),
        const [],
        const [],
        1,
      )
      ..mMdVersion = 1
      ..mMdEncodedJson = jsonEncode({magicKeyVisibility: hiddenVisibility});

class _PathProvider extends PathProviderPlatform {
  _PathProvider(this.path);

  final String path;

  @override
  Future<String?> getApplicationDocumentsPath() async => path;

  @override
  Future<String?> getApplicationSupportPath() async => path;

  @override
  Future<String?> getTemporaryPath() async => path;

  @override
  Future<String?> getApplicationCachePath() async => path;
}
