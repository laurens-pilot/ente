import 'dart:convert';
import 'dart:io';

import 'package:ente_auth/core/configuration.dart';
import 'package:ente_auth/services/authenticated_session.dart';
import 'package:ente_auth/services/authenticator_service.dart';
import 'package:ente_auth/services/preference_service.dart';
import 'package:ente_auth/src/rust/api/sync_api.dart';
import 'package:ente_auth/src/rust/frb_generated.dart';
import 'package:ente_auth/src/rust/third_party/ente_frb_lib/session.dart';
import 'package:ente_auth/store/authenticator_db.dart';
import 'package:ente_base/models/key_attributes.dart';
import 'package:ente_crypto_api/ente_crypto_api.dart';
import 'package:ente_frb/session.dart';
import 'package:ente_network/network.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:sqflite_common_ffi/sqflite_ffi.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const paths = MethodChannel('plugins.flutter.io/path_provider');
  late Directory root;
  late AuthenticatorDB db;
  late Configuration config;
  late AuthenticatorService service;
  late SharedPreferences prefs;
  final api = _SyncApi();

  setUpAll(() async {
    root = await Directory.systemTemp.createTemp('auth_sync_');
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(paths, (_) async => root.path);
    SharedPreferences.setMockInitialValues({});
    FlutterSecureStorage.setMockInitialValues({});
    PackageInfo.setMockInitialValues(
      appName: 'Ente Auth',
      packageName: 'io.ente.auth',
      version: '1',
      buildNumber: '1',
      buildSignature: '',
    );
    registerCryptoApi(_Crypto());
    EnteAuthRust.initMock(api: api);
    databaseFactory = databaseFactoryFfi;
    db = AuthenticatorDB.instance;
    config = Configuration.instance;
    await config.init([db]);
    await Network.instance.init(config);
    await PreferenceService.instance.init();
    service = AuthenticatorService.instance;
    await service.init();
    prefs = await SharedPreferences.getInstance();
  });

  setUp(() async {
    clearAuthenticatedSession();
    await db.clearTable();
    await prefs.clear();
    await config.setUserID(1);
    await config.setToken('token');
    await config.setKeyAttributes(
      KeyAttributes('', '', '', '', '', '', 0, 0, '', '', 'key', 'nonce'),
    );
    await config.setKey('a2V5');
  });

  tearDownAll(() async {
    clearAuthenticatedSession();
    await (await db.database).close();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(paths, null);
    await root.delete(recursive: true);
  });

  test(
    'a pending empty diff leaves the sync cursor cleared after logout',
    () async {
      await prefs.setInt('lastEntitySyncTime', 1);
      await db.insertOrReplace([
        const AuthEntity(
          id: 'removed',
          encryptedData: 'data',
          header: 'header',
          createdAt: 1,
          updatedAt: 1,
        ),
      ]);
      final requestedCursors = <int>[];
      api.diff = (cursor) async {
        requestedCursors.add(cursor);
        if (requestedCursors.length == 1) {
          return const AuthDiffPage(
            entities: [],
            deletedIds: ['removed'],
            nextCursor: 2,
            hasMore: true,
          );
        }
        expect(await db.getAll(), isEmpty);
        expect(prefs.getInt('lastEntitySyncTime'), 2);
        await config.logout();
        return AuthDiffPage(
          entities: const [],
          deletedIds: const [],
          nextCursor: cursor,
          hasMore: false,
        );
      };

      expect(await service.onlineSync(), isTrue);
      expect(requestedCursors, [1, 2]);
      expect(prefs.getInt('lastEntitySyncTime'), isNull);
    },
  );

  test(
    'insertOrReplace preserves pending local edits while applying remote updates',
    () async {
      await db.insertOrReplace([
        const AuthEntity(
          id: 'edited',
          encryptedData: 'remote-v1',
          header: 'h1',
          createdAt: 10,
          updatedAt: 10,
        ),
        const AuthEntity(
          id: 'unchanged',
          encryptedData: 'remote-old',
          header: 'h-old',
          createdAt: 10,
          updatedAt: 10,
        ),
      ]);
      final initialRows = await db.getAll();
      final editedRow = initialRows.firstWhere((row) => row.id == 'edited');
      await db.updateEntry(editedRow.generatedID, 'local-edit', 'h-local');

      await db.insertOrReplace([
        const AuthEntity(
          id: 'edited',
          encryptedData: 'remote-v1',
          header: 'h1',
          createdAt: 10,
          updatedAt: 10,
        ),
        const AuthEntity(
          id: 'unchanged',
          encryptedData: 'remote-new',
          header: 'h-new',
          createdAt: 10,
          updatedAt: 12,
        ),
        const AuthEntity(
          id: 'added',
          encryptedData: 'second-page',
          header: 'h-added',
          createdAt: 15,
          updatedAt: 15,
        ),
      ]);

      final rows = {for (final row in await db.getAll()) row.id!: row};
      expect(rows.keys, {'edited', 'unchanged', 'added'});
      expect(rows['edited']!.encryptedData, 'local-edit');
      expect(rows['edited']!.header, 'h-local');
      expect(rows['edited']!.shouldSync, isTrue);
      expect(rows['unchanged']!.encryptedData, 'remote-new');
      expect(rows['unchanged']!.shouldSync, isFalse);
      expect(rows['added']!.encryptedData, 'second-page');
      expect(rows['added']!.shouldSync, isFalse);
    },
  );

  group('changes made while an entry is being pushed', () {
    setUp(() {
      api.calls.clear();
      api.diff = (cursor) async => AuthDiffPage(
        entities: const [],
        deletedIds: const [],
        nextCursor: cursor,
        hasMore: false,
      );
    });

    test('an edit to a synced entry is kept and pushed next', () async {
      await db.insertOrReplace([
        const AuthEntity(
          id: 'a',
          encryptedData: 'v1',
          header: 'h1',
          createdAt: 1,
          updatedAt: 1,
        ),
      ]);
      final genID = (await db.getAll()).single.generatedID;
      await db.updateEntry(genID, 'v2', 'h2');
      api.onPush = (data) async {
        if (data == 'v2') await db.updateEntry(genID, 'v3', 'h3');
      };

      expect(await service.onlineSync(), isTrue);
      var row = (await db.getAll()).single;
      expect(
        (row.encryptedData, row.header, row.shouldSync),
        ('v3', 'h3', true),
      );

      expect(await service.onlineSync(), isTrue);
      row = (await db.getAll()).single;
      expect((row.encryptedData, row.shouldSync), ('v3', false));
      expect(api.calls, ['update a v2', 'update a v3']);
    });

    test('an edit to a new entry is kept and pushed next', () async {
      final genID = await db.insert('v1', 'h1');
      api.onPush = (data) async {
        if (data == 'v1') await db.updateEntry(genID, 'v2', 'h2');
      };

      expect(await service.onlineSync(), isTrue);
      final row = (await db.getAll()).single;
      expect(
        (row.id, row.encryptedData, row.shouldSync),
        ('id-v1', 'v2', true),
      );

      expect(await service.onlineSync(), isTrue);
      expect((await db.getAll()).single.shouldSync, isFalse);
      expect(api.calls, ['create v1', 'update id-v1 v2']);
    });

    test('later entries are pushed in their current state', () async {
      final first = await db.insert('first', 'h1');
      final edited = await db.insert('stale', 'h2');
      final deleted = await db.insert('deleted', 'h3');
      api.onPush = (data) async {
        if (data != 'first') return;
        await db.updateEntry(edited, 'fresh', 'h4');
        await db.deleteByIDs(generatedIDs: [deleted]);
      };

      expect(await service.onlineSync(), isTrue);
      expect(api.calls, ['create first', 'create fresh']);
      final rows = await db.getAll();
      expect(rows.map((row) => row.generatedID), [first, edited]);
      expect(rows.any((row) => row.shouldSync), isFalse);
    });

    test('a new entry deleted meanwhile is removed from the server', () async {
      final genID = await db.insert('v1', 'h1');
      api.onPush = (_) => db.deleteByIDs(generatedIDs: [genID]);

      expect(await service.onlineSync(), isTrue);
      expect(await db.getAll(), isEmpty);
      expect(api.calls, ['create v1', 'delete id-v1']);
    });
  });
}

class _SyncApi extends Fake implements EnteAuthRustApi {
  late Future<AuthDiffPage> Function(int) diff;
  final calls = <String>[];
  Future<void> Function(String encryptedData)? onPush;

  @override
  Future<String> crateApiSyncApiCreateEntity({
    required Session session,
    required String encryptedData,
    required String header,
  }) async {
    calls.add('create $encryptedData');
    await onPush?.call(encryptedData);
    return 'id-$encryptedData';
  }

  @override
  Future<void> crateApiSyncApiUpdateEntity({
    required Session session,
    required String id,
    required String encryptedData,
    required String header,
  }) async {
    calls.add('update $id $encryptedData');
    await onPush?.call(encryptedData);
  }

  @override
  Future<void> crateApiSyncApiDeleteEntity({
    required Session session,
    required String id,
  }) async => calls.add('delete $id');

  @override
  Session enteFrbLibSessionOpenSession({required OpenSessionInput input}) =>
      _Session();

  @override
  Future<AuthDiffPage> crateApiSyncApiGetDiff({
    required Session session,
    required int sinceTime,
  }) => diff(sinceTime);
}

class _Session extends Fake implements Session {
  @override
  void updateAuthToken({required String authToken}) {}

  @override
  void dispose() {}
}

class _Crypto extends Fake implements CryptoApi {
  @override
  Uint8List base642bin(String value) => base64Decode(value);
}
