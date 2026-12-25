import "dart:convert";
import "dart:io";

import "package:dio/dio.dart";
import "package:flutter/services.dart";
import "package:flutter_test/flutter_test.dart";
import "package:package_info_plus/package_info_plus.dart";
import "package:path_provider_platform_interface/path_provider_platform_interface.dart";
import "package:photos/app_mode.dart";
import "package:photos/core/configuration.dart";
import "package:photos/db/files_db.dart";
import "package:photos/db/ml/db.dart";
import "package:photos/gateways/entity/models/type.dart";
import "package:photos/models/file/file.dart";
import "package:photos/models/file/file_type.dart";
import "package:photos/models/local_entity_data.dart";
import "package:photos/models/ml/face/person.dart";
import "package:photos/models/search/generic_search_result.dart";
import "package:photos/models/search/search_constants.dart";
import "package:photos/service_locator.dart";
import "package:photos/services/entity_service.dart";
import "package:photos/services/machine_learning/face_ml/person/person_service.dart";
import "package:photos/services/search_service.dart";
import "package:photos/settings/local_settings.dart";
import "package:photos/src/rust/api/ml_db_api.dart"
    show MlStore, VectorPrecision;
import "package:photos/src/rust/frb_generated.dart";
import "package:shared_preferences/shared_preferences.dart";
import "package:worker_pool/worker_pool.dart";

const _missingFileID = 999;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final store = _MlStore();
  final entities = _EntityService();
  late Directory directory;
  late PathProviderPlatform previousPathProvider;
  late SharedPreferences preferences;

  setUpAll(() async {
    SharedPreferences.setMockInitialValues({});
    preferences = await SharedPreferences.getInstance();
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
    await Configuration.instance
        .init(preferences)
        .onError<MissingPluginException>((_, _) {});
    EntePhotosRust.initMock(api: _PhotosRustApi(store));
    directory = await Directory.systemTemp.createTemp("search_people_");
    previousPathProvider = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _PathProvider(directory.path);
    await WorkerPool.shared.start(workers: 1);
    await FilesDB.instance.insertMultiple([
      for (var id = 1; id <= 60; id++)
        EnteFile()
          ..uploadedFileID = id
          ..ownerID = 1
          ..collectionID = 1
          ..title = "photo_$id.jpg"
          ..fileType = FileType.image
          ..creationTime = 1000000 * id
          ..modificationTime = 1000000 * id,
    ]);
  });

  tearDownAll(() async {
    await (await FilesDB.instance.sqliteAsyncDB).close();
    PathProviderPlatform.instance = previousPathProvider;
    await directory.delete(recursive: true);
  });

  setUp(() async {
    await preferences.clear();
    entities.people = {
      "alex": PersonData(name: "Alex"),
      "alexander": PersonData(name: "ALEXANDER"),
      "sam": PersonData(name: "Sam", isPinned: true),
      "elodie": PersonData(name: "Élodie Alma"),
      "ignored": PersonData(name: "Alex Ignored", isHidden: true),
      "legacy": PersonData(name: "(hidden)"),
      "unnamed": PersonData(name: ""),
      "manual": PersonData(
        name: "Alma",
        manuallyAssigned: [41, 42, 41, _missingFileID],
      ),
      "manual_missing": PersonData(
        name: "Alva",
        manuallyAssigned: [_missingFileID],
      ),
      "no_photos": PersonData(name: "Alba"),
      "small": PersonData(name: "Al Small"),
      "shared_1": PersonData(name: "Alan"),
      "shared_2": PersonData(name: "Sal"),
    };
    store
      ..calls.clear()
      ..files = {
        "alex_1": [1, 2, 3],
        // File 3 has two faces of the same person.
        "alex_2": [3, 4, _missingFileID],
        "alexander_1": [5, 6, 7, 8, 9, 10],
        "sam_1": [11, 12],
        "elodie_1": [1, 13, 14],
        "ignored_1": [15, 16],
        "legacy_1": [17],
        "unnamed_1": [18],
        "manual_1": [41, 43],
        "small_1": [44],
        "shared": [45, 46, 47],
        "orphan": [48, 49],
        "nobody": [for (var id = 1; id <= 40; id++) id],
      }
      ..links = [
        ("alex", "alex_1"),
        ("alex", "alex_2"),
        ("alexander", "alexander_1"),
        ("sam", "sam_1"),
        ("elodie", "elodie_1"),
        ("ignored", "ignored_1"),
        ("legacy", "legacy_1"),
        ("unnamed", "unnamed_1"),
        ("manual", "manual_1"),
        ("small", "small_1"),
        ("shared_1", "shared"),
        ("shared_2", "shared"),
        ("deleted", "orphan"),
      ];
    PersonService.init(entities, MLDataDB.instance, preferences);
  });

  Future<List<GenericSearchResult>> named(String query) =>
      SearchService.instance.getAllFace(
        null,
        minClusterSize: 10,
        nameFilter: (name) => name.toLowerCase().contains(query.toLowerCase()),
      );

  test("a name filter returns the same people as filtering the list", () async {
    var people = 0;
    for (final key in PeopleSortKey.values) {
      await localSettings.setPeopleSortKey(key);
      for (final query in [
        ..."al|AL|aLeX|alexander|sam|é|É|e|elodie|small|sal|alan".split("|"),
        ..."alma|alva|alba|ignored|hidden|(| |zzz".split("|"),
      ]) {
        final filtered = await named(query);
        final all = await SearchService.instance.getAllFace(
          null,
          minClusterSize: 10,
        );
        expect(
          filtered.map(_describe),
          all
              .where(
                (result) =>
                    result.name().toLowerCase().contains(query.toLowerCase()),
              )
              .map(_describe),
          reason: "$key, query '$query'",
        );
        people += filtered.length;
      }
    }
    expect(people, greaterThan(0));

    await localSettings.setPeopleSortKey(PeopleSortKey.mostPhotos);
    expect((await named("al")).map((result) => result.name()), [
      "ALEXANDER",
      "Alex",
      "Alma",
      "Élodie Alma",
      "Sal",
      "Al Small",
    ]);
    expect(
      await SearchService.instance.getAllFace(
        null,
        minClusterSize: 10,
        fallbackMinClusterSize: 3,
        nameFilter: (name) => name == "Alba",
      ),
      isEmpty,
    );
  });

  test("a name filter keeps every link between clusters and people", () async {
    final links = [...store.links];
    for (final query in ["al", "alan", "sal", "sam", "zzz"]) {
      await named(query);
    }
    expect(store.links, links);
    expect(store.calls, isNot(contains(#removeClusterToPerson)));

    await SearchService.instance.getAllFace(null, minClusterSize: 10);
    expect(store.links, links..remove(("deleted", "orphan")));
  });

  test("a name filter only reads the faces of matching people", () async {
    expect(await named("zzz"), isEmpty);
    expect(await named("ignored"), isEmpty);
    expect(store.calls, isEmpty);

    await named("sam");
    expect(store.calls, [
      #getClusterIdToPersonId,
      #getFileIdToClusterIdSetForCluster,
    ]);
    expect(store.lastRequestedClusters, {"sam_1"});
  });

  test("a person can have more clusters than one query accepts", () async {
    for (var i = 0; i < 40000; i++) {
      store.files["alex_many_$i"] = [i % 60 + 1];
      store.links.add(("alex", "alex_many_$i"));
    }
    final links = [...store.links];
    final alex = (await named(
      "alex",
    )).singleWhere((result) => result.name() == "Alex");
    expect(alex.hierarchicalSearchFilter.matchedUploadedIDs, hasLength(60));
    expect(store.links, links);
  });

  test("local gallery has no names to filter", () async {
    await localSettings.setAppMode(AppMode.localGallery);
    addTearDown(() => localSettings.setAppMode(AppMode.enteGallery));
    expect(isLocalGalleryMode, isTrue);
    expect(await named("al"), isEmpty);
    expect(store.calls, isEmpty);
  });
}

String _describe(GenericSearchResult result) => [
  result.params[kPersonParamID],
  result.name(),
  result.params[kPersonPinned],
  result.params[kPersonWidgetKey],
  result.params[kFileID],
  result.resultFiles().map((file) => file.uploadedFileID).join(","),
  result.hierarchicalSearchFilter.matchedUploadedIDs.join(","),
].join(" | ");

class _MlStore extends Fake implements MlStore {
  final calls = <Symbol>[];
  var files = <String, List<int>>{};
  var links = <(String person, String cluster)>[];
  Set<String>? lastRequestedClusters;

  Map<int, Set<String>> _clustersByFile(bool Function(String) include) {
    final result = <int, Set<String>>{};
    for (final MapEntry(key: cluster, value: fileIDs) in files.entries) {
      if (!include(cluster)) continue;
      for (final fileID in fileIDs) {
        (result[fileID] ??= {}).add(cluster);
      }
    }
    return result;
  }

  @override
  Future<Map<int, Set<String>>> getFileIdToClusterIds() async {
    calls.add(#getFileIdToClusterIds);
    return _clustersByFile((_) => true);
  }

  @override
  Future<Map<int, Set<String>>> getFileIdToClusterIdSetForCluster({
    required Set<String> clusterIds,
  }) async {
    calls.add(#getFileIdToClusterIdSetForCluster);
    if (clusterIds.length > 32766) throw StateError("too many SQL variables");
    lastRequestedClusters = clusterIds;
    return _clustersByFile(clusterIds.contains);
  }

  @override
  Future<Map<String, String>> getClusterIdToPersonId() async {
    calls.add(#getClusterIdToPersonId);
    return {for (final (person, cluster) in links) cluster: person};
  }

  @override
  Future<void> removeClusterToPerson({
    required String personId,
    required String clusterId,
  }) async {
    calls.add(#removeClusterToPerson);
    links.remove((personId, clusterId));
  }
}

class _EntityService extends Fake implements EntityService {
  var people = <String, PersonData>{};

  @override
  int lastSyncTime(EntityType type) => 1;

  @override
  Future<List<LocalEntityData>> getEntities(EntityType type) async => [
    for (final MapEntry(key: id, value: person) in people.entries)
      LocalEntityData(
        id: id,
        type: type,
        data: jsonEncode(person.toJson()),
        ownerID: 1,
        updatedAt: 1,
      ),
  ];
}

class _PhotosRustApi extends Fake implements EntePhotosRustApi {
  _PhotosRustApi(this.store);

  final MlStore store;

  @override
  Future<MlStore> crateApiMlDbApiMlStoreOpen({
    required String path,
    required VectorPrecision precision,
  }) async => store;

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
}
