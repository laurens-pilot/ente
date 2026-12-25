import "dart:convert";

import "package:collection/collection.dart";
import "package:photos/models/file/file.dart";
import "package:photos/services/search_service.dart";

class SimilarFiles {
  final List<EnteFile> files;
  final Set<int> fileIds;
  double furthestDistance;

  SimilarFiles(this.files, this.furthestDistance)
    : fileIds = files.map((file) => file.uploadedFileID!).toSet();

  int get totalSize => files.fold(0, (sum, file) => sum + (file.fileSize ?? 0));

  bool get isEmpty => files.isEmpty;

  int get length => files.length;

  @override
  String toString() =>
      'SimilarFiles(files: $files, size: $totalSize, distance: $furthestDistance)';

  void removeFile(EnteFile file) {
    files.remove(file);
    fileIds.remove(file.uploadedFileID);
  }

  void addFile(EnteFile file) {
    files.add(file);
    fileIds.add(file.uploadedFileID!);
  }

  bool containsFile(EnteFile file) {
    return fileIds.contains(file.uploadedFileID);
  }

  Map<String, dynamic> toJson() {
    return {'fileIDs': fileIds.toList(), 'distance': furthestDistance};
  }

  String toJsonString() {
    return jsonEncode(toJson());
  }

  factory SimilarFiles.fromJson(
    Map<String, dynamic> json,
    Map<int, EnteFile> fileMap,
  ) {
    final fileIds = List<int>.from(json['fileIDs']);
    final furthestDistance = (json['distance'] as num).toDouble();

    final files = <EnteFile>[];
    for (final fileId in fileIds) {
      final file = fileMap[fileId];
      if (file == null) continue;
      files.add(file);
    }

    return SimilarFiles(files, furthestDistance);
  }

  static SimilarFiles fromJsonString(
    String jsonString,
    Map<int, EnteFile> fileMap,
  ) {
    return SimilarFiles.fromJson(jsonDecode(jsonString), fileMap);
  }
}

/// Removes [filesToDelete] from [groups] and drops the groups that are left with
/// at most one file. Files that were in no group stay in [filesToDelete].
///
/// `filesToAdd` holds, for each collection that loses its last file of a group,
/// the files of that group which are kept.
({Set<EnteFile> deleted, Map<int, Set<EnteFile>> filesToAdd})
deleteFromSimilarFiles(
  List<SimilarFiles> groups,
  Set<EnteFile> filesToDelete, {
  required bool createSymlink,
}) {
  final groupsByFileID = <int, List<SimilarFiles>>{
    for (final file in filesToDelete) ?file.uploadedFileID: [],
  };
  for (final group in groups) {
    for (final fileID in group.fileIds) {
      groupsByFileID[fileID]?.add(group);
    }
  }
  final deletedByGroup = <SimilarFiles, Set<EnteFile>>{};
  for (final file in filesToDelete) {
    final group = groupsByFileID[file.uploadedFileID]?.firstWhereOrNull(
      (group) => group.containsFile(file),
    );
    if (group == null) continue;
    group.removeFile(file);
    (deletedByGroup[group] ??= {}).add(file);
  }

  final deleted = <EnteFile>{};
  final filesToAdd = <int, Set<EnteFile>>{};
  for (final group in groups) {
    final groupDeleteFiles = deletedByGroup[group];
    if (groupDeleteFiles == null) continue;
    deleted.addAll(groupDeleteFiles);
    if (group.isEmpty || !createSymlink) continue;
    final filesToKeep = group.files;
    final collectionIDs = filesToKeep.map((file) => file.collectionID).toSet();
    for (final deletedFile in groupDeleteFiles) {
      final collectionID = deletedFile.collectionID;
      if (collectionIDs.contains(collectionID) || collectionID == null) {
        continue;
      }
      (filesToAdd[collectionID] ??= {}).addAll(filesToKeep);
    }
  }
  filesToDelete.removeAll(deleted);
  groups.removeWhere((group) => group.length <= 1);
  return (deleted: deleted, filesToAdd: filesToAdd);
}

class SimilarFilesCache {
  static const currentVersion = 2;

  final int version;
  final List<String> similarFilesJsonStringList;
  final Set<int> allCheckedFileIDs;
  final double distanceThreshold;
  final bool exact;

  List<SimilarFiles>? _similarFilesList;
  // Milliseconds since epoch.
  final int cachedTime;

  SimilarFilesCache({
    this.version = currentVersion,
    required this.similarFilesJsonStringList,
    required this.allCheckedFileIDs,
    required this.distanceThreshold,
    required this.exact,
    required this.cachedTime,
  });

  Future<List<SimilarFiles>> similarFilesList() async {
    final allFiles = await SearchService.instance.getAllFilesForSearch();
    final fileMap = <int, EnteFile>{};
    for (final file in allFiles) {
      if (file.uploadedFileID == null) continue;
      fileMap[file.uploadedFileID!] = file;
    }
    _similarFilesList ??= similarFilesJsonStringList.map((jsonString) {
      return SimilarFiles.fromJson(jsonDecode(jsonString), fileMap);
    }).toList();
    return _similarFilesList!;
  }

  List<Set<int>> fileIDGroupsWithin(double maxDistance) {
    final groups = <Set<int>>[];
    for (final jsonString in similarFilesJsonStringList) {
      final json = jsonDecode(jsonString) as Map<String, dynamic>;
      if ((json['distance'] as num).toDouble() <= maxDistance) {
        groups.add(Set<int>.from(json['fileIDs']));
      }
    }
    return groups;
  }

  Future<Set<int>> getGroupedFileIDs() async {
    final similarFiles = await similarFilesList();
    final groupedFileIDs = <int>{};
    for (final files in similarFiles) {
      groupedFileIDs.addAll(files.fileIds);
    }
    return groupedFileIDs;
  }

  factory SimilarFilesCache.fromJson(Map<String, dynamic> json) {
    return SimilarFilesCache(
      version: json['version'] as int? ?? 0,
      similarFilesJsonStringList: List<String>.from(
        json['similarFilesJsonStringList'],
      ),
      allCheckedFileIDs: Set<int>.from(json['allCheckedFileIDs']),
      distanceThreshold: (json['distanceThreshold'] as num).toDouble(),
      exact: json['exact'] as bool,
      cachedTime: json['cachedTime'] as int,
    );
  }

  Map<String, dynamic> toJson() {
    return {
      'version': version,
      'similarFilesJsonStringList': similarFilesJsonStringList,
      'allCheckedFileIDs': allCheckedFileIDs.toList(),
      'distanceThreshold': distanceThreshold,
      'exact': exact,
      'cachedTime': cachedTime,
    };
  }

  static String encodeToJsonString(SimilarFilesCache cache) {
    return jsonEncode(cache.toJson());
  }

  static SimilarFilesCache decodeFromJsonString(String jsonString) {
    return SimilarFilesCache.fromJson(jsonDecode(jsonString));
  }
}
