import "dart:io";

import "package:flutter_secure_storage/flutter_secure_storage.dart";
import "package:flutter_test/flutter_test.dart";
import "package:path_provider_platform_interface/path_provider_platform_interface.dart";
import "package:photos/core/configuration.dart";
import "package:photos/db/files_db.dart";
import "package:photos/models/file/file.dart";
import "package:photos/models/file/file_type.dart";
import "package:photos/src/rust/frb_generated.dart";
import "package:shared_preferences/shared_preferences.dart";
import "package:sqlite_async/sqlite3_common.dart";
import "package:sqlite_async/sqlite_async.dart";

const _userID = 7;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final files = FilesDB.instance;
  late Directory directory;
  late PathProviderPlatform previousPathProvider;

  setUpAll(() async {
    EntePhotosRust.initMock(api: _PhotosRustApi());
    directory = await Directory.systemTemp.createTemp("files_db_uploaded_id_");
    previousPathProvider = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _PathProvider(directory.path);
    FlutterSecureStorage.setMockInitialValues({});
    SharedPreferences.setMockInitialValues({Configuration.userIDKey: _userID});
    await Configuration.instance.init(await SharedPreferences.getInstance());
  });

  setUp(() => files.clearTable());

  tearDownAll(() async {
    await (await files.sqliteAsyncDB).close();
    PathProviderPlatform.instance = previousPathProvider;
    await directory.delete(recursive: true);
  });

  test("upgrading adds the index and keeps every row", () async {
    await files.insertMultiple([
      _file(uploadedFileID: 1, collectionID: 20),
      _file(uploadedFileID: 1, collectionID: 10),
      _file(uploadedFileID: 2, collectionID: 10, localID: "a"),
      _file(localID: "a"),
      _file(localID: "b"),
    ]);
    const allRows = "SELECT * FROM files ORDER BY _id";
    const indexes =
        "SELECT name FROM sqlite_master WHERE type = 'index' ORDER BY name";
    var db = await files.sqliteAsyncDB;
    final rows = await db.getAll(allRows);
    final expectedIndexes = await db.getAll(indexes);
    final version = (await db.get("PRAGMA user_version"))["user_version"];

    await db.execute("DROP INDEX uploaded_file_id_index");
    await db.execute("PRAGMA user_version = ${(version as int) - 1}");
    await db.close();
    // ignore: invalid_use_of_protected_member
    files.resetDatabaseFuture();

    db = await files.sqliteAsyncDB;
    expect((await db.get("PRAGMA user_version"))["user_version"], version);
    expect(await db.getAll(indexes), expectedIndexes);
    expect(await db.getAll(allRows), rows);
    expect((await db.get("PRAGMA integrity_check")).values.single, "ok");
  });

  group("query plans", () {
    late SqliteDatabase db;
    late _RecordingDatabase recorder;

    Future<void> useDatabase(SqliteDatabase database) async {
      // ignore: invalid_use_of_protected_member
      files.resetDatabaseFuture();
      await files.getOrOpenDatabase(() async => database);
    }

    Future<List<String>> plansOf(Future<Object?> Function() query) async {
      recorder.statements.clear();
      await query();
      expect(recorder.statements, isNotEmpty);
      return [
        for (final (sql, parameters) in recorder.statements)
          (await db.getAll(
            "EXPLAIN QUERY PLAN $sql",
            parameters,
          )).map((row) => row["detail"]).join("\n"),
      ];
    }

    setUp(() async {
      db = await files.sqliteAsyncDB;
      recorder = _RecordingDatabase(db);
      await useDatabase(recorder);
    });

    tearDown(() => useDatabase(db));

    test("rows of an uploaded file are found through an index", () async {
      final file = _file(uploadedFileID: 1, collectionID: 10);
      final lookups = <String, Future<Object?> Function()>{
        "getAnyUploadedFile": () => files.getAnyUploadedFile(1),
        "getFilesInAllCollection": () =>
            files.getFilesInAllCollection(1, _userID),
        "updateUploadedFileAcrossCollections": () =>
            files.updateUploadedFileAcrossCollections(file),
        "deleteMultipleUploadedFiles": () =>
            files.deleteMultipleUploadedFiles([1, 2]),
        "deleteFilesFromCollection": () =>
            files.deleteFilesFromCollection(10, [1, 2]),
        "removeFromCollection": () => files.removeFromCollection(10, [1, 2]),
        "doesFileExistInCollection": () =>
            files.doesFileExistInCollection(1, 10),
        "getFileIDToFileFromIDs": () => files.getFileIDToFileFromIDs([1, 2]),
        "getFilesFromIDs": () => files.getFilesFromIDs([1, 2]),
        "getAllRowsForUploadedFileIDs": () =>
            files.getAllRowsForUploadedFileIDs([1, 2]),
        "getAllFilesGroupByCollectionID": () =>
            files.getAllFilesGroupByCollectionID([1, 2]),
        "getAllCollectionIDsOfFile": () => files.getAllCollectionIDsOfFile(1),
        "getCollectionIDsForUploadedFileIDs": () =>
            files.getCollectionIDsForUploadedFileIDs([1, 2]),
        "updateSizeForUploadIDs": () => files.updateSizeForUploadIDs({1: 5}),
        "clearLocalIDsForUploadedFileIDs": () =>
            files.clearLocalIDsForUploadedFileIDs([1, 2]),
      };
      for (final MapEntry(key: name, value: lookup) in lookups.entries) {
        for (final plan in await plansOf(lookup)) {
          expect(
            plan,
            matches(RegExp(r"INDEX (uploaded_file_id_index|cid_uid)\b")),
            reason: name,
          );
          expect(plan, isNot(contains("SCAN")), reason: name);
        }
      }
    });

    // Without statistics, SQLite takes any indexed value to be rare, but all
    // files that are not uploaded share one.
    test("the index is not used to find files that are not uploaded", () async {
      final queries = <String, Future<Object?> Function()>{
        "getFilesPendingForUpload": files.getFilesPendingForUpload,
        "getUnUploadedLocalFiles": files.getUnUploadedLocalFiles,
        "getUnUploadedLocalFilesPendingOfflineProcessing": () => files
            .getUnUploadedLocalFilesPendingOfflineProcessing(1, limit: 500),
        "getPendingUploadForCollection": () =>
            files.getPendingUploadForCollection(10),
        "deleteUnSyncedLocalFiles": () =>
            files.deleteUnSyncedLocalFiles(["a", "b"]),
        "countProcessedOfflineFiles": () =>
            files.countProcessedOfflineFiles(1, capturedBefore: 1),
        "countOfflineFilesCapturedBetween": () =>
            files.countOfflineFilesCapturedBetween(
              1,
              capturedFrom: 1,
              capturedBefore: 2,
            ),
      };
      for (final MapEntry(key: name, value: query) in queries.entries) {
        for (final plan in await plansOf(query)) {
          expect(plan, isNot(contains("uploaded_file_id_index")), reason: name);
        }
      }
    });
  });

  test("the order callers rely on does not follow insertion or IDs", () async {
    await files.insertMultiple([
      _file(uploadedFileID: 2, collectionID: 30, title: "2 in 30"),
      _file(uploadedFileID: 1, collectionID: 30, title: "1 in 30"),
      _file(uploadedFileID: 1, collectionID: 10, title: "1 in 10"),
      _file(uploadedFileID: 1, collectionID: 20, title: "1 in 20"),
      _file(uploadedFileID: 2, collectionID: 10, title: "2 in 10"),
      _file(localID: "a", title: "not uploaded"),
    ]);

    expect((await files.getAllCollectionIDsOfFile(1)).toList(), [10, 20, 30]);

    // The remaining lookups return rows in the order they were added.
    expect((await files.getAnyUploadedFile(1))?.title, "1 in 30");
    expect((await files.getFileIDToFileFromIDs([1, 2])).keys, [2, 1]);
    final byCollection = await files.getAllFilesGroupByCollectionID([1, 2]);
    expect(byCollection.keys, [30, 10, 20]);
    expect(byCollection[30]!.map((file) => file.title), ["2 in 30", "1 in 30"]);
    expect(byCollection[10]!.map((file) => file.title), ["1 in 10", "2 in 10"]);
  });
}

EnteFile _file({
  int? uploadedFileID,
  int? collectionID,
  String? localID,
  String title = "photo.jpg",
}) => EnteFile()
  ..uploadedFileID = uploadedFileID
  ..collectionID = collectionID
  ..localID = localID
  ..ownerID = uploadedFileID == null ? null : _userID
  ..title = title
  ..fileType = FileType.image
  ..creationTime = 100
  ..modificationTime = 100;

/// Passes everything on to [_db] and keeps the statements.
class _RecordingDatabase extends Fake implements SqliteDatabase {
  _RecordingDatabase(this._db);

  final SqliteDatabase _db;
  final statements = <(String, List<Object?>)>[];

  @override
  Future<ResultSet> getAll(String sql, [List<Object?> parameters = const []]) {
    statements.add((sql, parameters));
    return _db.getAll(sql, parameters);
  }

  @override
  Future<Row> get(String sql, [List<Object?> parameters = const []]) {
    statements.add((sql, parameters));
    return _db.get(sql, parameters);
  }

  @override
  Future<ResultSet> execute(String sql, [List<Object?> parameters = const []]) {
    statements.add((sql, parameters));
    return _db.execute(sql, parameters);
  }

  @override
  Future<void> executeBatch(String sql, List<List<Object?>> parameterSets) {
    statements.add((sql, parameterSets.first));
    return _db.executeBatch(sql, parameterSets);
  }

  @override
  Future<T> writeTransaction<T>(
    Future<T> Function(SqliteWriteContext tx) callback, {
    Duration? lockTimeout,
  }) => _db.writeTransaction(
    (tx) => callback(_RecordingTransaction(tx, statements)),
    lockTimeout: lockTimeout,
  );
}

class _RecordingTransaction extends Fake implements SqliteWriteContext {
  _RecordingTransaction(this._tx, this._statements);

  final SqliteWriteContext _tx;
  final List<(String, List<Object?>)> _statements;

  @override
  Future<ResultSet> execute(String sql, [List<Object?> parameters = const []]) {
    _statements.add((sql, parameters));
    return _tx.execute(sql, parameters);
  }

  @override
  Future<Row> get(String sql, [List<Object?> parameters = const []]) =>
      _tx.get(sql, parameters);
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
