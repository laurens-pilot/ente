import "dart:typed_data";

import "package:collection/collection.dart";

/// Capture times by uploaded file ID, in 16 bytes per file.
class CaptureTimes {
  final Int64List _fileIDs;
  final Int64List _times;

  CaptureTimes._(this._fileIDs, this._times);

  factory CaptureTimes(Map<int, int> timeByFileID) {
    final fileIDs = Int64List.fromList(timeByFileID.keys.toList())..sort();
    return CaptureTimes._(
      fileIDs,
      Int64List.fromList([for (final id in fileIDs) timeByFileID[id]!]),
    );
  }

  int? operator [](int fileID) {
    final index = binarySearch(_fileIDs, fileID);
    return index == -1 ? null : _times[index];
  }
}
