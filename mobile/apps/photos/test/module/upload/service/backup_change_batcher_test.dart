import 'dart:async';
import 'dart:math';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:photos/core/event_bus.dart';
import 'package:photos/db/upload_locks_db.dart';
import 'package:photos/events/backup_updated_event.dart';
import 'package:photos/models/backup/backup_item.dart';
import 'package:photos/models/backup/backup_item_status.dart';
import 'package:photos/models/backup/backup_items_change.dart';
import 'package:photos/models/file/file.dart';
import 'package:photos/models/file/file_type.dart';
import 'package:photos/module/upload/service/backup_change_batcher.dart';
import 'package:photos/module/upload/service/file_uploader.dart';
import 'package:photos/module/upload/service/upload_queue.dart';

void main() {
  test('merges the changes of one go and keeps their order', () async {
    final changes = <BackupItemsChange>[];
    final batcher = BackupChangeBatcher(changes.add);
    final uploading = _item('a', BackupItemStatus.uploading);

    batcher.add(_upsert('a'));
    batcher.add(_upsert('b'));
    batcher.add(BackupItemsChange(upserts: {'a': uploading}));
    batcher.add(_removal('c'));
    expect(changes, isEmpty);
    await pumpEventQueue();

    expect(changes, hasLength(1));
    expect(changes.single.upserts.keys, ['a', 'b']);
    expect(changes.single.upserts['a'], same(uploading));
    expect(changes.single.removedLocalIDs, {'c'});

    batcher.add(_upsert('d'));
    await pumpEventQueue();
    expect(changes, hasLength(2));
    expect(changes.last.upserts.keys, ['d']);
    expect(changes.last.removedLocalIDs, isEmpty);
    expect(changes.first.upserts.keys, ['a', 'b']);
  });

  test('an item removed and added again moves to the end', () async {
    final changes = <BackupItemsChange>[];
    final batcher = BackupChangeBatcher(changes.add);
    batcher.add(_upsert('a'));
    batcher.add(_upsert('b'));
    await pumpEventQueue();

    batcher.add(_removal('a'));
    batcher.add(_upsert('a'));
    batcher.add(_upsert('c'));
    await pumpEventQueue();

    expect(changes, hasLength(3));
    expect(changes[1].removedLocalIDs, {'a'});
    expect(changes[1].upserts, isEmpty);
    expect(changes[2].upserts.keys, ['a', 'c']);
    expect(_applied(changes).keys, ['b', 'a', 'c']);
  });

  test('an item added and then removed is reported as both', () async {
    final changes = <BackupItemsChange>[];
    final batcher = BackupChangeBatcher(changes.add);

    batcher.add(_upsert('a'));
    batcher.add(_upsert('b'));
    batcher.add(_removal('a'));
    await pumpEventQueue();

    expect(changes, hasLength(2));
    expect(changes[0].upserts.keys, ['a', 'b']);
    expect(changes[1].upserts, isEmpty);
    expect(changes[1].removedLocalIDs, {'a'});
    expect(_applied(changes).keys, ['b']);
  });

  test('a change made during delivery is sent after it', () async {
    final changes = <BackupItemsChange>[];
    late final BackupChangeBatcher batcher;
    batcher = BackupChangeBatcher((change) {
      changes.add(change);
      if (change.upserts.containsKey('a')) {
        batcher.add(_removal('a'));
        batcher.add(_upsert('b'));
      }
    });

    batcher.add(_upsert('a'));
    await pumpEventQueue();

    expect(changes, hasLength(2));
    expect(changes[0].upserts.keys, ['a']);
    expect(changes[1].removedLocalIDs, {'a'});
    expect(changes[1].upserts.keys, ['b']);
  });

  test('an error while sending does not stop later changes', () async {
    final changes = <BackupItemsChange>[];
    final errors = <Object>[];
    await runZonedGuarded(() async {
      final batcher = BackupChangeBatcher((change) {
        changes.add(change);
        if (changes.length == 1) throw StateError('listener');
      });
      batcher.add(_upsert('a'));
      await pumpEventQueue();
      batcher.add(_upsert('b'));
      await pumpEventQueue();
    }, (error, _) => errors.add(error));

    expect(errors, [isStateError]);
    expect(changes, hasLength(2));
    expect(changes.last.upserts.keys, ['b']);
  });

  test('listeners end in the state of the queue', () async {
    for (var seed = 0; seed < 200; seed++) {
      final random = Random(seed);
      final items = <String, BackupItem>{};
      final openedLater = <String, BackupItem>{};
      var hasOpened = false;
      final batcher = BackupChangeBatcher((change) {
        _apply(change, items);
        if (hasOpened) _apply(change, openedLater);
      });
      final queue = UploadQueue(batcher.add);
      final active = <UploadQueueItem>[];

      void add() {
        final localID = 'local-${random.nextInt(8)}';
        queue.add(_file(localID), 1).item.completer.future.ignore();
      }

      for (var step = 0; step < 40; step++) {
        switch (random.nextInt(6)) {
          case 0 || 1:
            add();
          case 2:
            final item = queue.startNext(
              maximumConcurrentUploads: 4,
              maximumConcurrentVideoUploads: 2,
            );
            if (item != null) active.add(item);
          case 3 when active.isNotEmpty:
            final item = active.removeAt(random.nextInt(active.length));
            random.nextBool()
                ? queue.complete(item, item.file)
                : queue.fail(item, _QueueError());
            queue.finishAttempt(item);
            if (random.nextBool()) {
              queue.add(_file(item.localID), 1).item.completer.future.ignore();
            }
          case 4 when random.nextInt(4) == 0:
            queue.clear(_QueueError());
          case 5:
            await null;
        }
        // A screen that opens here starts from the queue, before the changes
        // that are still waiting are sent.
        if (step == 20) {
          openedLater.addAll(queue.backupItems);
          hasOpened = true;
        }
      }
      await pumpEventQueue();

      final expected = queue.backupItems.entries.map((e) => (e.key, e.value));
      expect(items.entries.map((e) => (e.key, e.value)), expected);
      expect(openedLater.entries.map((e) => (e.key, e.value)), expected);
    }
  });

  test('queueing many files fires one event', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    // Uploads that have started wait for the network check.
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(
          const MethodChannel('dev.fluttercommunity.plus/connectivity'),
          (_) => Completer<Object?>().future,
        );
    final events = <BackupUpdatedEvent>[];
    final subscription = Bus.instance.on<BackupUpdatedEvent>().listen(
      events.add,
    );
    addTearDown(subscription.cancel);
    final uploader = FileUploader.forTesting(
      uploadLocks: _UploadLocksDB(),
      allowUpload: (_) => true,
      getTempDirectory: () => '',
    );

    final localIDs = [for (var i = 0; i < 500; i++) 'local-$i'];
    for (final localID in localIDs) {
      uploader.upload(_file(localID), 1).ignore();
    }
    await pumpEventQueue();

    expect(events, hasLength(1));
    expect(events.single.upserts.keys, localIDs);
    expect(events.single.upserts, uploader.allBackups);
    expect(events.single.upserts.values.map((item) => item.status), [
      for (var i = 0; i < 500; i++)
        i < FileUploader.kMaximumConcurrentUploads
            ? BackupItemStatus.uploading
            : BackupItemStatus.inQueue,
    ]);

    final error = _QueueError();
    uploader.clearQueue(error);
    uploader.upload(_file('local-new'), 1).ignore();
    await pumpEventQueue();

    expect(events, hasLength(2));
    expect(events.last.upserts, hasLength(497));
    expect(events.last.upserts['local-499']!.error, same(error));
    expect(_applied(events.map((event) => event.change)), uploader.allBackups);
  });
}

/// Keeps the items the way the backup status screen does.
void _apply(BackupItemsChange change, Map<String, BackupItem> items) {
  change.removedLocalIDs.forEach(items.remove);
  items.addAll(change.upserts);
}

Map<String, BackupItem> _applied(Iterable<BackupItemsChange> changes) {
  final items = <String, BackupItem>{};
  for (final change in changes) {
    _apply(change, items);
  }
  return items;
}

BackupItemsChange _upsert(String localID) =>
    BackupItemsChange(upserts: {localID: _item(localID)});

BackupItemsChange _removal(String localID) =>
    BackupItemsChange(removedLocalIDs: {localID});

BackupItem _item(
  String localID, [
  BackupItemStatus status = BackupItemStatus.inQueue,
]) => BackupItem(status: status, file: _file(localID), collectionID: 1);

EnteFile _file(String localID) => EnteFile()
  ..localID = localID
  ..fileType = FileType.image;

class _QueueError extends Error {}

class _UploadLocksDB extends Fake implements UploadLocksDB {}
