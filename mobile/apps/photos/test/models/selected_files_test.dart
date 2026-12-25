import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:photos/models/file/dummy_file.dart';
import 'package:photos/models/file/file.dart';
import 'package:photos/models/file/trash_file.dart';
import 'package:photos/models/selected_files.dart';

void main() {
  for (final isLocal in [false, true]) {
    test('${isLocal ? 'Local' : 'Album'} aliases share selection identity', () {
      final selection = SelectedFiles(dedupeByUploadID: true);
      addTearDown(selection.dispose);
      final first = EnteFile()
        ..generatedID = 1
        ..localID = 'photo'
        ..uploadedFileID = isLocal ? null : 10;
      final alias = EnteFile()
        ..generatedID = 2
        ..localID = isLocal ? 'photo' : 'other'
        ..uploadedFileID = 10;

      selection.selectAll({first, alias});
      expect(selection.files, {first});
      expect(selection.isFileSelected(alias), isTrue);
      selection.selectAll({alias});
      selection.retainFiles({alias});
      expect(selection.files, {first});
      selection.toggleSelection(alias);
      expect(selection.files, isEmpty);
      selection.replaceSelection({first, alias});
      expect(selection.files, {first});
      selection.toggleGroupSelection({alias});
      expect(selection.files, isEmpty);
      selection.selectAll({first});
      selection.unSelectAll({alias});
      expect(selection.files, isEmpty);
    });
  }

  test('default selection keeps separate database rows', () {
    final selection = SelectedFiles();
    addTearDown(selection.dispose);
    final first = EnteFile()
      ..generatedID = 1
      ..uploadedFileID = 10;
    final other = EnteFile()
      ..generatedID = 2
      ..uploadedFileID = 10;

    selection.toggleSelection(first);
    selection.toggleSelection(other);
    expect(selection.files, {first, other});
  });

  test(
    'upload IDs take precedence while local and generated aliases match',
    () {
      final selection = SelectedFiles(dedupeByUploadID: true);
      addTearDown(selection.dispose);
      final first = EnteFile()
        ..generatedID = 1
        ..localID = 'photo'
        ..uploadedFileID = 10;
      final second = EnteFile()
        ..generatedID = 1
        ..localID = 'photo'
        ..uploadedFileID = 20;
      final localAlias = EnteFile()..localID = 'photo';
      final generatedAlias = EnteFile()..generatedID = 1;
      final differentUpload = EnteFile()
        ..generatedID = 1
        ..localID = 'photo'
        ..uploadedFileID = 30;

      selection.selectAll({first, second});
      expect(selection.files.toList(), [first, second]);
      expect(selection.isFileSelected(localAlias), isTrue);
      expect(selection.isFileSelected(generatedAlias), isTrue);
      expect(selection.isFileSelected(differentUpload), isFalse);
      selection.toggleSelection(localAlias);
      expect(selection.files, {second});
      expect(selection.isFileSelected(localAlias), isTrue);
      selection.unSelectAll({first});
      expect(selection.files, {second});
      selection.retainFiles({first});
      expect(selection.files, isEmpty);

      selection.selectAll({localAlias});
      expect(selection.isFileSelected(differentUpload), isTrue);
    },
  );

  test('public set edits and identity mutations keep membership current', () {
    final selection = SelectedFiles(dedupeByUploadID: true);
    addTearDown(selection.dispose);
    final first = EnteFile()
      ..generatedID = 1
      ..localID = 'photo'
      ..uploadedFileID = 10;
    final second = EnteFile()
      ..generatedID = 2
      ..uploadedFileID = 10;
    final alias = EnteFile()..uploadedFileID = 10;

    selection.files.addAll({first, second});
    selection.files.remove(first);
    expect(selection.isFileSelected(alias), isTrue);
    selection.files.retainAll({first});
    expect(selection.isFileSelected(alias), isFalse);
    selection.files.add(first);
    selection.mutateFile(first, () {
      first.uploadedFileID = 20;
      first.localID = null;
    });
    expect(selection.isFileSelected(alias), isFalse);
    expect(selection.isFileSelected(EnteFile()..localID = 'photo'), isFalse);
    expect(selection.isFileSelected(EnteFile()..uploadedFileID = 20), isTrue);
    expect(selection.files.first, first);
    expect(selection.files.last, first);
    selection.files.removeWhere((file) => file.uploadedFileID == 20);
    expect(selection.isFileSelected(first), isFalse);
    selection.files.add(first);
    selection.files.clear();
    expect(selection.isFileSelected(first), isFalse);
  });

  test('a file without any ID is never shown as selected', () {
    final selection = SelectedFiles();
    addTearDown(selection.dispose);
    final file = EnteFile();
    selection.selectAll({file});
    expect(selection.files, {file});
    expect(selection.isFileSelected(file), isFalse);
  });

  test('selection matches other versions of a file', () {
    final selection = SelectedFiles();
    addTearDown(selection.dispose);
    final file = EnteFile()
      ..generatedID = 1
      ..localID = 'photo';
    selection.selectAll({file});

    final uploaded = EnteFile()
      ..generatedID = 1
      ..uploadedFileID = 10
      ..localID = 'photo';
    expect(selection.files.contains(uploaded), isFalse);
    expect(selection.isFileSelected(uploaded), isTrue);

    file.uploadedFileID = 10; // Changes hashCode while in the set.
    expect(selection.files.contains(file), isFalse);
    expect(selection.isFileSelected(file), isTrue);
  });

  test('a selected file stays selected when its local ID is cleared', () {
    final selection = SelectedFiles();
    addTearDown(selection.dispose);
    final file = EnteFile()
      ..generatedID = 1
      ..uploadedFileID = 10
      ..localID = 'photo';
    selection.selectAll({file});
    file.localID = null; // Changes hashCode while in the set.
    expect(selection.files.contains(file), isFalse);
    expect(selection.isFileSelected(file), isTrue);
  });

  test('finding a selected file does not read the whole selection', () {
    final selection = SelectedFiles();
    addTearDown(selection.dispose);
    final files = [for (var i = 1; i <= 1000; i++) _CountingFile(i)];
    selection.selectAll(files.toSet());
    _CountingFile.reads = 0;
    expect(selection.isFileSelected(files.last), isTrue);
    expect(_CountingFile.reads, lessThan(100));
  });

  test('selected state equals a scan of the selection', () {
    // The rule for separate database rows, checked against every selected file.
    bool scan(SelectedFiles selection, EnteFile a) => selection.files.any((b) {
      if (a.generatedID != null && b.generatedID != null) {
        return a.generatedID == b.generatedID;
      }
      if (a.uploadedFileID != null && b.uploadedFileID != null) {
        return a.uploadedFileID == b.uploadedFileID;
      }
      return a.localID != null && a.localID == b.localID;
    });

    for (var seed = 0; seed < 200; seed++) {
      final random = Random(seed);
      int? id() => random.nextInt(4) == 0 ? null : random.nextInt(6);
      EnteFile newFile() {
        if (random.nextInt(12) == 0) return DummyFile(groupID: 'day', index: 1);
        return (random.nextInt(6) == 0 ? EnteTrashFile() : EnteFile())
          ..generatedID = id()
          ..uploadedFileID = id()
          ..localID = id()?.toString();
      }

      final selection = SelectedFiles();
      final files = [for (var i = 0; i < 12; i++) newFile()];
      EnteFile any() => files[random.nextInt(files.length)];
      Set<EnteFile> some() => {
        for (var i = random.nextInt(5); i >= 0; i--) any(),
      };

      void check(String reason) {
        for (final file in [...files, newFile(), ...selection.files]) {
          expect(
            selection.isFileSelected(file),
            scan(selection, file),
            reason: 'seed $seed, $reason',
          );
        }
      }

      for (var step = 0; step < 40; step++) {
        final operation = random.nextInt(8);
        switch (operation) {
          case 0:
            selection.toggleSelection(any());
          case 1:
            selection.selectAll(some());
          case 2:
            selection.unSelectAll(some());
          case 3:
            selection.toggleGroupSelection(some());
          case 4:
            selection.replaceSelection(some());
          case 5:
            selection.retainFiles(some());
          case 6:
            final file = any();
            selection.mutateFile(file, () => file.uploadedFileID = id());
          case 7:
            files[random.nextInt(files.length)] = newFile();
        }
        check('step $step, operation $operation');

        // An ID changed without mutateFile leaves a stale hash in the set.
        final file = any();
        final uploadedFileID = file.uploadedFileID;
        final localID = file.localID;
        if (random.nextBool()) {
          file.uploadedFileID = id();
        } else {
          file.localID = null;
        }
        check('step $step, stale hash');
        file.uploadedFileID = uploadedFileID;
        file.localID = localID;
      }
      selection.dispose();
    }
  });
}

class _CountingFile extends EnteFile {
  _CountingFile(this._generatedID);

  static var reads = 0;
  final int _generatedID;

  @override
  int? get generatedID {
    reads++;
    return _generatedID;
  }
}
