import 'dart:convert';
import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path_provider_platform_interface/path_provider_platform_interface.dart';
import 'package:photos/db/ml/db.dart';
import 'package:photos/gateways/entity/models/type.dart';
import 'package:photos/models/file/file.dart';
import 'package:photos/models/local_entity_data.dart';
import 'package:photos/models/ml/face/person.dart';
import 'package:photos/services/entity_service.dart';
import 'package:photos/services/machine_learning/face_ml/person/person_service.dart';
import 'package:photos/src/rust/frb_generated.dart';
import 'package:photos/utils/hierarchical_search_util.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:worker_pool/worker_pool.dart';

void main() {
  final library = Platform.environment['ENTE_PHOTOS_FRB_LIBRARY'] ?? '';
  late Directory tempDir;
  late PathProviderPlatform previousPathProvider;

  group(
    'curateFaceFilters',
    () {
      setUpAll(() async {
        TestWidgetsFlutterBinding.ensureInitialized();
        await EntePhotosRust.init(
          externalLibrary: ExternalLibrary.open(library),
        );
        previousPathProvider = PathProviderPlatform.instance;
        tempDir = Directory.systemTemp.createTempSync(
          'face_filters_bridge_test_',
        );
        PathProviderPlatform.instance = _FakePathProvider(tempDir.path);
        await WorkerPool.shared.start(workers: 1);
        SharedPreferences.setMockInitialValues({});
        PersonService.init(
          _FakeEntityService([
            PersonEntity('alice', PersonData(name: 'Alice')),
            PersonEntity(
              'bob',
              PersonData(name: 'Bob', manuallyAssigned: [3, 77]),
            ),
            PersonEntity(
              'carol',
              PersonData(name: 'Carol', manuallyAssigned: [5]),
            ),
            PersonEntity(
              'dan',
              PersonData(name: 'Dan', manuallyAssigned: [77]),
            ),
            PersonEntity('eve', PersonData(name: 'Eve', isHidden: true)),
          ]),
          MLDataDB.instance,
          await SharedPreferences.getInstance(),
        );
      });

      tearDownAll(() async {
        await WorkerPool.shared.stop();
        PathProviderPlatform.instance = previousPathProvider;
        tempDir.deleteSync(recursive: true);
      });

      test('needs no face data', () async {
        expect(await _chips([]), isEmpty);
        expect(await _chips([_file(null), _file(6)]), isEmpty);
        expect(await _chips([_file(6), _file(5)]), [('Carol', 1, 5)]);
      });

      test('counts the faces of the files on the page', () async {
        final db = MLDataDB.instance;
        await db.updateFaceIdToClusterId({
          '2_a': 'alice-1',
          '2_b': 'alice-1',
          '2_c': 'alice-2',
          '3_a': 'bob',
          '4_a': 'alice-1',
          '4_b': 'eve',
          for (var id = 10; id < 20; id++) '${id}_a': 'large',
          for (var id = 20; id < 29; id++) '${id}_a': 'small',
          for (var id = 200; id < 300; id++) ...{
            '${id}_a': 'alice-1',
            '${id}_b': 'small',
            '${id}_c': 'elsewhere',
          },
        });
        await db.bulkAssignClusterToPersonID({
          'alice-1': 'alice',
          'alice-2': 'alice',
          'bob': 'bob',
          'eve': 'eve',
        });

        final page = [
          for (final id in [null, -1, 4, 2, 2, 3, 5, 6]) _file(id),
          for (var id = 10; id < 29; id++) _file(id),
        ];
        expect(await _chips(page), [
          ('Alice', 2, 4),
          ('Bob', 1, 3),
          ('Carol', 1, 5),
          ('large', 10, 10),
        ]);
        expect(await _chips(page.reversed.toList()), [
          ('Bob', 1, 3),
          ('Alice', 2, 2),
          ('Carol', 1, 5),
          ('large', 10, 19),
        ]);
      });
    },
    skip: library.isEmpty
        ? 'Set ENTE_PHOTOS_FRB_LIBRARY to run against Rust'
        : false,
  );
}

Future<List<(String, int, int?)>> _chips(List<EnteFile> files) async => [
  for (final filter in await curateFaceFilters(files))
    (
      filter.faceName ?? filter.clusterId!,
      filter.occurrence,
      filter.faceFile?.uploadedFileID,
    ),
];

EnteFile _file(int? uploadedFileID) =>
    EnteFile()..uploadedFileID = uploadedFileID;

class _FakePathProvider extends PathProviderPlatform {
  _FakePathProvider(this.path);

  final String path;

  @override
  Future<String?> getApplicationDocumentsPath() async => path;
}

class _FakeEntityService extends Fake implements EntityService {
  _FakeEntityService(this.persons);

  final List<PersonEntity> persons;

  @override
  int lastSyncTime(EntityType type) => 1;

  @override
  Future<List<LocalEntityData>> getEntities(EntityType type) async => [
    for (final person in persons)
      LocalEntityData(
        id: person.remoteID,
        type: type,
        data: jsonEncode(person.data.toJson()),
        ownerID: 1,
        updatedAt: 1,
      ),
  ];
}
