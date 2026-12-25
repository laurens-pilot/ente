import 'dart:async';

import 'package:photos/models/backup/backup_item.dart';
import 'package:photos/models/backup/backup_items_change.dart';

/// Merges the changes made in one go, such as queueing a whole library, into
/// one change.
class BackupChangeBatcher {
  BackupChangeBatcher(this._onChange);

  final void Function(BackupItemsChange change) _onChange;
  final _upserts = <String, BackupItem>{};
  final _removedLocalIDs = <String>{};

  bool get _isEmpty => _upserts.isEmpty && _removedLocalIDs.isEmpty;

  void add(BackupItemsChange change) {
    // A merged change cannot say whether an item was added or removed last.
    if (change.removedLocalIDs.any(_upserts.containsKey) ||
        change.upserts.keys.any(_removedLocalIDs.contains)) {
      _flush();
    }
    if (_isEmpty) {
      scheduleMicrotask(_flush);
    }
    _upserts.addAll(change.upserts);
    _removedLocalIDs.addAll(change.removedLocalIDs);
  }

  void _flush() {
    if (_isEmpty) {
      return;
    }
    final change = BackupItemsChange(
      upserts: _upserts,
      removedLocalIDs: _removedLocalIDs,
    );
    _upserts.clear();
    _removedLocalIDs.clear();
    _onChange(change);
  }
}
