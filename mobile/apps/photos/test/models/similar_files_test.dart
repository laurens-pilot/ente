import "dart:math";

import "package:flutter_test/flutter_test.dart";
import "package:photos/models/file/file.dart";
import "package:photos/models/similar_files.dart";

void main() {
  test("keeps an album represented when its only copy is deleted", () {
    final kept = _file(1, collectionID: 10);
    final sameAlbum = _file(2, collectionID: 10);
    final otherAlbum = _file(3, collectionID: 20);
    final untouched = SimilarFiles([_file(4), _file(5)], 0);
    final groups = [
      SimilarFiles([kept, sameAlbum, otherAlbum], 0),
      untouched,
    ];
    final notInAnyGroup = _file(6);
    final filesToDelete = {otherAlbum, notInAnyGroup, sameAlbum};

    final result = deleteFromSimilarFiles(
      groups,
      filesToDelete,
      createSymlink: true,
    );

    expect(groups, [untouched]);
    expect(result.deleted.toList(), [otherAlbum, sameAlbum]);
    expect(result.filesToAdd, {
      20: {kept},
    });
    expect(filesToDelete, {notInAnyGroup});
  });

  test("a deleted file only leaves the first group that has it", () {
    final shared = _file(1);
    final first = SimilarFiles([_file(2), shared, _file(3)], 0);
    final second = SimilarFiles([_file(4), shared], 0);
    final groups = [first, second];

    final result = deleteFromSimilarFiles(groups, {
      shared,
    }, createSymlink: true);

    expect(groups, [first, second]);
    expect(first.fileIds, {2, 3});
    expect(second.fileIds, {4, 1});
    expect(result.deleted, {shared});
  });

  // The page used to scan every file to delete for every group. The faster
  // version has to leave the same groups and send the same requests.
  test("matches a scan of all files for every group", () {
    final random = Random(7);
    for (var round = 0; round < 500; round++) {
      final maxID = 1 + random.nextInt(60);
      // A small ID range puts files in several groups, and gives several rows
      // the same upload ID.
      final rows = [
        for (var row = 0; row < 80; row++)
          _file(
            random.nextInt(maxID),
            generatedID: row,
            collectionID: random.nextInt(6) == 0 ? null : random.nextInt(5),
          ),
      ];
      final groupRows = [
        for (var i = random.nextInt(12); i > 0; i--)
          [
            for (var j = random.nextInt(7); j > 0; j--)
              rows[random.nextInt(rows.length)],
          ],
      ];
      List<SimilarFiles> buildGroups() => [
        for (final (i, files) in groupRows.indexed)
          SimilarFiles([...files], i / 1000),
      ];
      final selection = {
        for (var i = random.nextInt(60); i > 0; i--)
          rows[random.nextInt(rows.length)],
        if (random.nextBool()) EnteFile()..generatedID = 1000,
      };
      final createSymlink = random.nextInt(10) > 0;

      final expectedGroups = buildGroups();
      final expectedLeft = {...selection};
      final expected = _deleteByScanning(
        expectedGroups,
        expectedLeft,
        createSymlink,
      );
      final groups = buildGroups();
      final left = {...selection};
      final result = deleteFromSimilarFiles(
        groups,
        left,
        createSymlink: createSymlink,
      );

      expect(_describe(groups, left, result), [
        ..._describe(expectedGroups, expectedLeft, expected),
      ], reason: "round $round");
    }
  });
}

EnteFile _file(int uploadedFileID, {int? generatedID, int? collectionID = 1}) =>
    EnteFile()
      ..generatedID = generatedID ?? uploadedFileID
      ..uploadedFileID = uploadedFileID
      ..collectionID = collectionID;

typedef _Result = ({Set<EnteFile> deleted, Map<int, Set<EnteFile>> filesToAdd});

List<Object> _describe(
  List<SimilarFiles> groups,
  Set<EnteFile> left,
  _Result result,
) => [
  for (final group in groups)
    (
      group.furthestDistance,
      group.files.map((file) => file.tag).join(","),
      group.fileIds.join(","),
    ),
  left.map((file) => file.tag).join(","),
  result.deleted.map((file) => file.tag).join(","),
  for (final MapEntry(:key, :value) in result.filesToAdd.entries)
    (key, value.map((file) => file.tag).join(",")),
];

_Result _deleteByScanning(
  List<SimilarFiles> groups,
  Set<EnteFile> filesToDelete,
  bool createSymlink,
) {
  final filesToAdd = <int, Set<EnteFile>>{};
  final deleted = <EnteFile>{};
  final groupsToRemove = <SimilarFiles>{};
  for (final group in groups) {
    final groupDeleteFiles = <EnteFile>{};
    for (final file in filesToDelete) {
      if (group.containsFile(file)) {
        group.removeFile(file);
        groupDeleteFiles.add(file);
        deleted.add(file);
        if (group.isEmpty) {
          break;
        }
      }
    }
    if (group.length <= 1) {
      groupsToRemove.add(group);
    }
    filesToDelete.removeAll(groupDeleteFiles);
    if (!group.isEmpty && createSymlink) {
      final filesToKeep = group.files;
      final collectionIDs = filesToKeep.map((file) => file.collectionID);
      for (final deletedFile in groupDeleteFiles) {
        final collectionID = deletedFile.collectionID;
        if (collectionID != null && !collectionIDs.contains(collectionID)) {
          filesToAdd.putIfAbsent(collectionID, () => {}).addAll(filesToKeep);
        }
      }
    }
  }
  groupsToRemove.forEach(groups.remove);
  return (deleted: deleted, filesToAdd: filesToAdd);
}
