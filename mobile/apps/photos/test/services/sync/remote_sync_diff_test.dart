import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:dio/dio.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:package_info_plus/package_info_plus.dart';
import 'package:path_provider_platform_interface/path_provider_platform_interface.dart';
import 'package:photos/core/configuration.dart';
import 'package:photos/core/event_bus.dart';
import 'package:photos/db/files_db.dart';
import 'package:photos/events/collection_updated_event.dart';
import 'package:photos/events/diff_sync_complete_event.dart';
import 'package:photos/events/files_updated_event.dart';
import 'package:photos/events/local_photos_updated_event.dart';
import 'package:photos/main.dart';
import 'package:photos/models/file/file.dart';
import 'package:photos/models/file/file_type.dart';
import 'package:photos/service_locator.dart';
import 'package:photos/services/app_lifecycle_service.dart';
import 'package:photos/services/collections_service.dart';
import 'package:photos/services/notification_service.dart';
import 'package:photos/services/sync/diff_fetcher.dart';
import 'package:photos/services/sync/remote_sync_service.dart';
import 'package:photos/src/rust/frb_generated.dart';
import 'package:shared_preferences/shared_preferences.dart';

const _userID = 42;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final http = _HttpAdapter();
  late Directory directory;
  late _Server server;
  final collections = _Collections();
  late RemoteSyncService service;
  final events = <String>[];

  setUpAll(() async {
    isProcessBg = false;
    EntePhotosRust.initMock(api: _RustApi());
    directory = await Directory.systemTemp.createTemp('remote_sync_diff_');
    final previousPaths = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _Paths(directory.path);
    SharedPreferences.setMockInitialValues({
      'ls.internal_user_disabled': true,
      'remote_flags': '{}',
      Configuration.userIDKey: _userID,
    });
    final prefs = await SharedPreferences.getInstance();
    Dio dio() =>
        Dio(BaseOptions(baseUrl: 'http://localhost'))..httpClientAdapter = http;
    ServiceLocator.instance.init(
      prefs,
      dio(),
      dio(),
      dio(),
      PackageInfo(
        appName: 'test',
        packageName: 'test',
        version: '1',
        buildNumber: '1',
      ),
    );
    AppLifecycleService.instance.init(prefs);
    NotificationService.instance.init(prefs);
    FlutterSecureStorage.setMockInitialValues({});
    await Configuration.instance.init(prefs);
    service = RemoteSyncService.forTesting(
      filesDB: FilesDB.instance,
      configuration: _Configuration(),
      collectionsService: collections,
      diffFetcher: _DiffFetcher(() => server),
    )..init(prefs);
    final subscriptions = [
      Bus.instance.on<FilesUpdatedEvent>().listen((event) {
        final collectionID = event is CollectionUpdatedEvent
            ? event.collectionID
            : null;
        events.add(
          '${event.source} $collectionID '
          '${event.updatedFiles.map((f) => f.uploadedFileID).toList()}',
        );
      }),
      Bus.instance.on<DiffSyncCompleteEvent>().listen((_) {
        events.add('complete');
      }),
    ];
    addTearDown(() async {
      for (final subscription in subscriptions) {
        await subscription.cancel();
      }
      await (await FilesDB.instance.sqliteAsyncDB).close();
      PathProviderPlatform.instance = previousPaths;
      await directory.delete(recursive: true);
    });
  });

  setUp(() async {
    await (await FilesDB.instance.sqliteAsyncDB).execute('DELETE FROM files');
    server = _Server();
    collections
      ..server = server
      ..syncTimes.clear();
    events.clear();
    http.requests = 0;
  });

  Future<List<(int, int)>> rows() async => [
    for (final row in await (await FilesDB.instance.sqliteAsyncDB).getAll(
      'SELECT collection_id c, uploaded_file_id u FROM files ORDER BY c, u',
    ))
      (row['c'] as int, row['u'] as int),
  ];

  Future<void> until(bool Function() condition) async {
    while (!condition()) {
      await Future<void>.delayed(const Duration(milliseconds: 1));
    }
  }

  /// Runs [body] while album 2 loads and the later albums' pages wait.
  Future<void> whileSecondAlbumLoads(Future<void> Function() body) async {
    final release = server.holdNext(2);
    final sync = service.sync();
    await until(() => server.answered >= server.collectionCount - 1);
    await body();
    await pumpEventQueue();
    release.complete();
    await sync;
  }

  test('overlaps requests but applies albums in order', () async {
    for (var collection = 1; collection <= 12; collection++) {
      server.add(collection, collection * 10);
      server.add(collection, 1000);
    }
    for (var file = 0; file < 5; file++) {
      server.add(3, 300 + file);
    }
    await service.sync();
    await pumpEventQueue();

    expect(server.maxInFlight, inInclusiveRange(2, 6));
    // One request per page: none repeated, none for an album without changes.
    expect(server.requests.length, server.requests.toSet().length);
    expect(server.requests.map((r) => r.$1).toSet(), {
      for (var i = 1; i <= 12; i++) i,
    });
    expect(server.requests.where((r) => r.$1 == 3).length, 4);
    final applied = events
        .where((e) => e.startsWith('syncUpdateFromRemote null'))
        .toList();
    expect(applied, [
      'syncUpdateFromRemote null [10, 1000]',
      'syncUpdateFromRemote null [20, 1000]',
      'syncUpdateFromRemote null [30, 1000]',
      'syncUpdateFromRemote null [300, 301]',
      'syncUpdateFromRemote null [302, 303]',
      'syncUpdateFromRemote null [304]',
      for (var i = 4; i <= 12; i++) 'syncUpdateFromRemote null [${i}0, 1000]',
    ]);
    expect(events.last, 'complete');
    expect(await rows(), server.liveRows());

    // Deletions and additions in a later sync.
    server
      ..remove(2, 20)
      ..remove(3, 301)
      ..add(5, 51);
    server.requests.clear();
    events.clear();
    await service.sync();
    await pumpEventQueue();
    expect(server.requests.map((r) => r.$1), [2, 3, 5]);
    expect(events, [
      'syncDeleteFromRemote 2 [20]',
      'syncDeleteFromRemote null [20]',
      'syncDeleteFromRemote 3 [301]',
      'syncDeleteFromRemote null [301]',
      'syncUpdateFromRemote null [51]',
      'syncUpdateFromRemote 5 [51]',
      'complete',
    ]);
    expect(await rows(), server.liveRows());
  });

  test('requests the first page alone', () async {
    server
      ..add(1, 7)
      ..add(2, 8);
    final release = server.holdNext(1);
    final sync = service.sync();
    await until(() => server.requests.isNotEmpty);
    await pumpEventQueue();
    expect(server.requests, [(1, 0)]);
    release.complete();
    await sync;
    expect(server.requests, [(1, 0), (2, 0)]);
  });

  test('a page fetched before a deletion does not undo it', () async {
    server
      ..add(1, 7)
      ..add(2, 8)
      ..add(3, 7);
    await whileSecondAlbumLoads(() async {
      // Deleted through album 1, but album 3's waiting page has the file too.
      server
        ..remove(1, 7)
        ..remove(3, 7);
      await FilesDB.instance.deleteMultipleUploadedFiles([7]);
      Bus.instance.fire(
        CollectionUpdatedEvent(
          1,
          [_file(1, 7)],
          'deleteFilesEverywhere',
          type: EventType.deletedFromEverywhere,
        ),
      );
    });
    expect(await rows(), [(2, 8)]);
    expect(server.requests.where((r) => r.$1 == 3).length, 2);
  });

  test('a page fetched before a file returned does not remove it', () async {
    server
      ..add(1, 7)
      ..add(2, 8)
      ..add(3, 9)
      ..remove(3, 9);
    await whileSecondAlbumLoads(() async {
      server.add(3, 9);
      await FilesDB.instance.insertMultiple([_file(3, 9)]);
      Bus.instance.fire(CollectionUpdatedEvent(3, [_file(3, 9)], 'moveTo'));
    });
    expect(await rows(), [(1, 7), (2, 8), (3, 9)]);
  });

  test('a page fetched before an album is deleted is not stored', () async {
    server
      ..add(1, 7)
      ..add(2, 8)
      ..add(3, 9);
    await whileSecondAlbumLoads(() async {
      server.errors[3] = 404;
      service.discardPagesFetchedAhead();
    });
    expect(await rows(), [(1, 7), (2, 8)]);
    expect(collections.syncTimes[3], isNull);
  });

  test('a page fetched before another sync of the album is not used', () async {
    server
      ..add(1, 7)
      ..add(2, 8)
      ..add(3, 9);
    await whileSecondAlbumLoads(() async {
      server
        ..remove(3, 9)
        ..add(3, 10);
      await service.syncCollection(3);
      expect(await rows(), contains((3, 10)));
    });
    expect(await rows(), [(1, 7), (2, 8), (3, 10)]);
  });

  test('a page discarded while it loads is requested again', () async {
    server
      ..add(1, 7)
      ..add(2, 8);
    server.holdNext(2);
    final sync = service.sync();
    await until(() => server.requests.length == 2);
    await pumpEventQueue();
    server.remove(2, 8);
    service.discardPagesFetchedAhead();
    await sync;
    expect(await rows(), [(1, 7)]);
  });

  test('a page whose connection failed is requested again', () async {
    for (var collection = 1; collection <= 5; collection++) {
      server.add(collection, collection * 10);
    }
    server.dropped.addAll([3, 4]);
    await service.sync();
    expect(await rows(), server.liveRows());
    expect(server.requests.map((r) => r.$1), [1, 2, 3, 4, 5, 3, 4]);
  });

  test(
    'changes to files that are only on the device discard nothing',
    () async {
      server
        ..add(1, 7)
        ..add(2, 8)
        ..add(3, 9);
      await whileSecondAlbumLoads(() async {
        Bus.instance.fire(
          LocalPhotosUpdatedEvent([EnteFile()..localID = 'a'], source: 'test'),
        );
      });
      expect(server.requests.length, 3);
    },
  );

  for (final status in [404, 500]) {
    test('a $status for one album keeps the sync resumable there', () async {
      for (var collection = 1; collection <= 9; collection++) {
        server.add(collection, collection * 10);
      }
      server.errors.addAll({4: status, 6: status});
      await service.sync();
      await pumpEventQueue();
      expect(await rows(), [(1, 10), (2, 20), (3, 30)]);
      expect(collections.syncTimes.keys, [1, 2, 3]);
      expect(server.requests.map((r) => r.$1), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
      for (var collection = 5; collection <= 9; collection++) {
        expect(server.cancelTokens[collection]!.isCancelled, isTrue);
      }
      expect(events, isNot(contains('complete')));

      server.errors.clear();
      server.requests.clear();
      await service.sync();
      await pumpEventQueue();
      expect(server.requests.map((r) => r.$1), [4, 5, 6, 7, 8, 9]);
      expect(await rows(), server.liveRows());
    });
  }

  test('a logout stops the sync without storing waiting pages', () async {
    server
      ..add(1, 7)
      ..add(2, 8)
      ..add(3, 9);
    await service.sync();
    server
      ..add(1, 17)
      ..add(2, 18)
      ..remove(3, 9);
    server.answered = 0;
    await whileSecondAlbumLoads(() async {
      server.errors.addAll({1: 401, 2: 401, 3: 401});
      collections.syncTimes.clear();
      await FilesDB.instance.clearTable();
    });
    // Album 2's request was already in flight, which could happen before too.
    expect(collections.syncTimes.keys, [2]);
  });

  group('requests for a diff page', () {
    Future<Map<String, dynamic>> fetch([CancelToken? token]) =>
        DiffFetcher().fetchDiffPage(1, 0, cancelToken: token);

    test('are retried when the connection fails', () async {
      http.failures = [
        const SocketException('Connection refused'),
        const HttpException('Connection closed while receiving data'),
      ];
      expect(await fetch(), {'diff': <Object>[], 'hasMore': false});
      expect(http.requests, 3);
    });

    test('give up after two retries', () async {
      http.failures = List.filled(9, const SocketException('unreachable'));
      await expectLater(fetch(), throwsA(isA<DioException>()));
      expect(http.requests, 3);
    });

    test('are not retried after a response', () async {
      for (final status in [400, 401, 404, 429, 500, 503]) {
        http
          ..requests = 0
          ..failures = [status];
        await expectLater(fetch(), throwsA(isA<DioException>()));
        expect(http.requests, 1, reason: '$status');
      }
      http
        ..requests = 0
        ..failures = ['<html>'];
      await expectLater(fetch(), throwsA(isA<DioException>()));
      expect(http.requests, 1);
    });

    test('are not retried once cancelled', () async {
      http.failures = List.filled(9, const SocketException('unreachable'));
      final token = CancelToken();
      final result = expectLater(fetch(token), throwsA(isA<DioException>()));
      await until(() => http.requests == 1);
      token.cancel();
      await result;
      expect(http.requests, 1);
    });
  });
}

EnteFile _file(int collection, int id) => EnteFile()
  ..uploadedFileID = id
  ..collectionID = collection
  ..ownerID = _userID
  ..title = '$id.jpg'
  ..hash = '$id'
  ..fileType = FileType.image
  ..creationTime = id
  ..modificationTime = id;

/// Keeps one row per file and album, like the server: a change replaces the row.
class _Server {
  static const pageSize = 2;
  final _rows = <int, Map<int, (int time, bool deleted)>>{};
  final _held = <int, Completer<void>>{};
  final requests = <(int, int)>[];
  final cancelTokens = <int, CancelToken>{};
  final errors = <int, int>{};
  final dropped = <int>{};
  var _time = 0;
  var _inFlight = 0;
  var maxInFlight = 0;
  var answered = 0;

  int get collectionCount => _rows.length;

  void add(int collection, int file) =>
      (_rows[collection] ??= {})[file] = (++_time, false);
  void remove(int collection, int file) =>
      _rows[collection]![file] = (++_time, true);
  Completer<void> holdNext(int collection) =>
      _held[collection] = Completer<void>();

  Map<int, int> updateTimes() => _rows.map(
    (id, rows) => MapEntry(id, rows.values.map((r) => r.$1).reduce(max)),
  );

  List<(int, int)> liveRows() => [
    for (final MapEntry(key: collection, value: rows) in _rows.entries)
      for (final file in rows.keys.toList()..sort())
        if (!rows[file]!.$2) (collection, file),
  ];

  Future<Map<String, dynamic>> page(
    int collection,
    int since,
    CancelToken? cancelToken,
  ) async {
    requests.add((collection, since));
    if (cancelToken != null) cancelTokens[collection] = cancelToken;
    maxInFlight = max(maxInFlight, ++_inFlight);
    // The response is a snapshot taken when the request arrives.
    final status = errors[collection];
    final rows =
        _rows[collection]!.entries.where((e) => e.value.$1 > since).toList()
          ..sort((a, b) => a.value.$1.compareTo(b.value.$1));
    try {
      await Future<void>.delayed(const Duration(milliseconds: 1));
      await Future.any([
        _held.remove(collection)?.future ?? Future<void>.value(),
        ?cancelToken?.whenCancel,
      ]);
      if (cancelToken?.cancelError case final error?) throw error;
      if (dropped.remove(collection)) {
        throw DioException.connectionError(
          requestOptions: RequestOptions(),
          reason: 'dropped',
        );
      }
      if (status != null) {
        final options = RequestOptions();
        throw DioException.badResponse(
          statusCode: status,
          requestOptions: options,
          response: Response(requestOptions: options, statusCode: status),
        );
      }
      return {
        'diff': rows.take(pageSize).toList(),
        'hasMore': rows.length > pageSize,
      };
    } finally {
      _inFlight--;
      answered++;
    }
  }
}

/// Skips decryption, which needs native code.
class _DiffFetcher extends DiffFetcher {
  _DiffFetcher(this.server);
  final _Server Function() server;

  @override
  Future<Map<String, dynamic>> fetchDiffPage(
    int collectionID,
    int sinceTime, {
    int maxRetries = 2,
    CancelToken? cancelToken,
  }) => server().page(collectionID, sinceTime, cancelToken);

  @override
  Future<Diff> getEncryptedFilesDiff(
    int collectionID,
    int sinceTime, {
    Future<Map<String, dynamic>?>? page,
  }) async {
    final response = await page ?? await fetchDiffPage(collectionID, sinceTime);
    final rows = (response['diff'] as List).cast<MapEntry<int, (int, bool)>>();
    EnteFile file(MapEntry<int, (int, bool)> row) =>
        _file(collectionID, row.key)..updationTime = row.value.$1;
    return Diff(
      [for (final row in rows.where((r) => !r.value.$2)) file(row)],
      [for (final row in rows.where((r) => r.value.$2)) file(row)],
      response['hasMore'] as bool,
      rows.isEmpty ? 0 : rows.last.value.$1,
    );
  }
}

class _Collections extends Fake implements CollectionsService {
  late _Server server;
  final syncTimes = <int, int>{};

  @override
  bool hasSyncedCollections() => false;
  @override
  Future<void> sync() async {}
  @override
  Future<Map<int, int>> getCollectionIDsToBeSynced() async =>
      server.updateTimes()
        ..removeWhere((id, time) => time <= getCollectionSyncTime(id));
  @override
  int getCollectionSyncTime(int id) => syncTimes[id] ?? 0;
  @override
  Future<bool> setCollectionSyncTime(int id, int? time) async {
    syncTimes[id] = time!;
    return true;
  }
}

class _Configuration extends Fake implements Configuration {
  @override
  bool hasConfiguredAccount() => true;
  @override
  int? getUserID() => _userID;
}

class _RustApi extends Fake implements EntePhotosRustApi {
  @override
  int crateApiMetadataApiPhotoLocalTime({
    required int creationTime,
    String? localDateTime,
    required int utcOffsetSeconds,
  }) => creationTime;
}

class _Paths extends PathProviderPlatform {
  _Paths(this.path);
  final String path;
  @override
  Future<String?> getApplicationDocumentsPath() async => path;
  @override
  Future<String?> getApplicationSupportPath() async => path;
  @override
  Future<String?> getTemporaryPath() async => path;
}

/// Answers with an empty page once [failures] (errors, statuses or bodies) are used up.
class _HttpAdapter implements HttpClientAdapter {
  List<Object> failures = [];
  int requests = 0;

  @override
  Future<ResponseBody> fetch(
    RequestOptions options,
    Stream<Uint8List>? requestStream,
    Future<void>? cancelFuture,
  ) async {
    if (options.path != '/collections/v2/diff') return _reply(200, '{}');
    requests++;
    final failure = failures.isEmpty ? null : failures.first;
    failures = failures.skip(1).toList();
    if (failure is Exception) throw failure;
    return _reply(
      failure is int ? failure : 200,
      failure is String ? failure : jsonEncode({'diff': [], 'hasMore': false}),
    );
  }

  ResponseBody _reply(int status, String body) => ResponseBody.fromString(
    body,
    status,
    headers: {
      Headers.contentTypeHeader: [Headers.jsonContentType],
    },
  );

  @override
  void close({bool force = false}) {}
}
