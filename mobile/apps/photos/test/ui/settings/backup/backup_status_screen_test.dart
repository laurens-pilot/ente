import "dart:convert";
import "dart:io";
import "dart:math";

import "package:ente_strings/ente_strings.dart";
import "package:flutter_test/flutter_test.dart";
import "package:material_ui/material_ui.dart";
import "package:path_provider_platform_interface/path_provider_platform_interface.dart";
import "package:photos/core/cache/thumbnail_in_memory_cache.dart";
import "package:photos/core/configuration.dart";
import "package:photos/core/constants.dart";
import "package:photos/core/event_bus.dart";
import "package:photos/db/files_db.dart";
import "package:photos/ente_theme_data.dart";
import "package:photos/events/backup_updated_event.dart";
import "package:photos/events/file_uploaded_event.dart";
import "package:photos/models/backup/backup_item.dart";
import "package:photos/models/backup/backup_item_status.dart";
import "package:photos/models/file/file.dart";
import "package:photos/models/file/file_type.dart";
import "package:photos/module/upload/service/file_uploader.dart";
import "package:photos/module/upload/service/upload_queue.dart";
import "package:photos/services/favorites_service.dart";
import "package:photos/services/search_service.dart";
import "package:photos/src/rust/frb_generated.dart";
import "package:photos/ui/settings/backup/backup_item_card.dart";
import "package:photos/ui/settings/backup/backup_status_screen.dart";

import "../../account/accounts_test_support.dart";

void main() {
  late Directory directory;
  late PathProviderPlatform previousPathProvider;
  late UploadQueue queue;
  late int lastUploadedFileID;

  setUpAll(() async {
    await initializeAccountsTest(FakeAccountsClient());
    await Configuration.instance.setUserID(1);
    EntePhotosRust.dispose();
    EntePhotosRust.initMock(api: _LocalTimeRustApi());
    directory = await Directory.systemTemp.createTemp("backup_status_");
    previousPathProvider = PathProviderPlatform.instance;
    PathProviderPlatform.instance = _PathProvider(directory.path);
    await FilesDB.instance.insertMultiple([
      for (final id in [2, 3, 1]) _uploaded(_file("history-$id"), id),
    ]);
    await FavoritesService.instance.initFav();
    // Cached here, because each widget test has its own clock.
    await SearchService.instance.getAllFilesForSearch();
  });

  tearDownAll(() async {
    await (await FilesDB.instance.sqliteAsyncDB).close();
    PathProviderPlatform.instance = previousPathProvider;
    await directory.delete(recursive: true);
  });

  setUp(() {
    lastUploadedFileID = 3;
    queue = UploadQueue(
      (change) => Bus.instance.fire(BackupUpdatedEvent(change)),
    );
    FileUploader.instance = _Uploader(queue);
  });

  void add(EnteFile file) => queue.add(file, 1).item.completer.future.ignore();

  UploadQueueItem? start() => queue.startNext(
    maximumConcurrentUploads: 4,
    maximumConcurrentVideoUploads: 2,
  );

  void progress(UploadQueueItem item, int percent) =>
      queue.updateBackupProgress(item, item.localID, percent, 100);

  void finish(UploadQueueItem item) {
    final file = _uploaded(_file(item.localID), ++lastUploadedFileID);
    Bus.instance.fire(FileUploadedEvent(file));
    queue
      ..complete(item, file)
      ..finishAttempt(item);
  }

  Future<void> show(WidgetTester tester, {required double height}) async {
    tester.view
      ..physicalSize = Size(400, height)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        theme: lightThemeData,
        localizationsDelegates: StringsLocalizations.localizationsDelegates,
        supportedLocales: StringsLocalizations.supportedLocales,
        home: const BackupStatusScreen(),
      ),
    );
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 200)),
    );
    await tester.pump();
  }

  Future<void> close(WidgetTester tester) async {
    await tester.pumpWidget(const SizedBox());
    // Thumbnails cancel their loading a moment after they are disposed.
    await tester.pump(const Duration(milliseconds: 20));
  }

  Future<void> showChanges(WidgetTester tester) async {
    // The event bus delivers in a microtask, which has to run before the frame.
    await tester.idle();
    await tester.pump();
  }

  List<BackupItemCard> cards(WidgetTester tester) =>
      tester.widgetList<BackupItemCard>(find.byType(BackupItemCard)).toList();

  for (var seed = 0; seed < 10; seed++) {
    testWidgets("the list is the sorted queue and the history, run $seed", (
      tester,
    ) async {
      final random = Random(seed);
      final files = [for (var i = 0; i < 24; i++) _file("$i")];
      final history = [for (var id = 1; id <= 3; id++) "history-$id"];
      final running = <UploadQueueItem>[];
      T pick<T>(List<T> items) => items[random.nextInt(items.length)];

      void change({bool canFinish = true}) {
        switch (random.nextInt(16)) {
          case 0 || 1 || 2:
            final waiting = files
                .where((file) => !history.contains(file.localID))
                .toList();
            if (waiting.isNotEmpty) add(pick(waiting));
          case 3 || 4 || 5:
            final item = start();
            if (item != null) running.add(item);
          case 6 || 7 || 8 || 9 when running.isNotEmpty:
            progress(pick(running), random.nextInt(100));
          case 10 when running.isNotEmpty:
            final item = pick(running);
            queue.resetBackupProgress(item, item.localID);
          case 11 when running.isNotEmpty:
            queue.moveToBackground(pick(running)).ignore();
          case 12 when running.isNotEmpty:
            final item = pick(running);
            running.remove(item);
            queue
              ..fail(item, StateError("failed"))
              ..finishAttempt(item);
          case 13 when running.isNotEmpty && canFinish:
            final item = pick(running);
            running.remove(item);
            finish(item);
            history.add(item.localID);
          case 14 when running.isNotEmpty:
            // Uploaded, but not yet removed from the queue.
            final item = pick(running);
            queue.markBackupUploaded(item, item.localID);
          case 15 when random.nextInt(4) == 0:
            queue.clear(StateError("connection lost"));
        }
      }

      for (var i = 0; i < 30; i++) {
        change(canFinish: false);
      }
      await show(tester, height: 4000);

      for (var step = 0; step < 150; step++) {
        for (var i = random.nextInt(4); i >= 0; i--) {
          change();
        }
        await showChanges(tester);

        final backups = queue.backupItems.values;
        final expected = [
          for (final status in BackupItemStatus.values)
            if (status != BackupItemStatus.uploaded)
              ...backups.where((item) => item.status == status),
        ];
        final shown = cards(tester).map((card) => card.item).toList();
        expect(shown.take(expected.length), expected, reason: "step $step");
        expect(
          shown.skip(expected.length).map((item) => item.file.localID),
          history.reversed,
          reason: "step $step",
        );
      }
      await close(tester);
    });
  }

  testWidgets("a progress update rebuilds only the card of its file", (
    tester,
  ) async {
    for (var i = 0; i < 4; i++) {
      add(_file("$i"));
    }
    start();
    final item = start()!;
    await show(tester, height: 2000);
    final before = cards(tester);
    expect(before, hasLength(7));

    progress(item, 40);
    await showChanges(tester);

    final after = cards(tester);
    expect(after[1].item.progressPercent, 40);
    for (final index in [0, 2, 3, 4, 5, 6]) {
      expect(after[index], same(before[index]));
    }
    await close(tester);
  });

  testWidgets("scrolled down, the list keeps its place and its cards", (
    tester,
  ) async {
    for (var i = 0; i < 60; i++) {
      add(_file("$i"));
    }
    final first = start()!, second = start()!;
    await show(tester, height: 600);
    final position = tester
        .state<ScrollableState>(find.byType(Scrollable).first)
        .position;
    position.jumpTo(2000);
    await tester.pump();

    final shown = cards(tester);
    final file = shown[shown.length ~/ 2].item.file;
    Element card() => find
        .byWidgetPredicate(
          (widget) =>
              widget is BackupItemCard &&
              widget.item.file.localID == file.localID,
        )
        .evaluate()
        .single;
    final element = card();

    progress(first, 30);
    await showChanges(tester);
    finish(second);
    progress(start()!, 70);
    await showChanges(tester);
    expect(position.pixels, 2000);
    expect(card(), same(element));

    position.jumpTo(0);
    await tester.pump();
    expect(cards(tester)[0].item.progressPercent, 30);
    expect(cards(tester)[1].item.progressPercent, 70);
    await close(tester);
  });
}

// A 1x1 PNG.
final _thumbnail = base64Decode(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
);

EnteFile _file(String localID) {
  final file = EnteFile()
    ..localID = localID
    ..title = "$localID.jpg"
    ..deviceFolder = "Camera"
    ..fileType = FileType.image
    ..creationTime = 1
    ..modificationTime = 1;
  ThumbnailInMemoryLruCache.put(file, _thumbnail, thumbnailSmallSize);
  return file;
}

EnteFile _uploaded(EnteFile file, int uploadedFileID) {
  file
    ..uploadedFileID = uploadedFileID
    ..ownerID = 1
    ..collectionID = 1;
  ThumbnailInMemoryLruCache.put(file, _thumbnail, thumbnailSmallSize);
  return file;
}

class _Uploader extends Fake implements FileUploader {
  _Uploader(this._queue);

  final UploadQueue _queue;

  @override
  Map<String, BackupItem> get allBackups => _queue.backupItems;
}

class _PathProvider extends PathProviderPlatform {
  _PathProvider(this._path);

  final String _path;

  @override
  Future<String?> getApplicationDocumentsPath() async => _path;

  @override
  Future<String?> getApplicationSupportPath() async => _path;

  @override
  Future<String?> getTemporaryPath() async => _path;
}

class _LocalTimeRustApi extends Fake implements EntePhotosRustApi {
  @override
  int crateApiMetadataApiPhotoLocalTime({
    required int creationTime,
    String? localDateTime,
    required int utcOffsetSeconds,
  }) => creationTime + utcOffsetSeconds * Duration.microsecondsPerSecond;
}
