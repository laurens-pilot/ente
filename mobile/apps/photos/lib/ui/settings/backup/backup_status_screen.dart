// ignore_for_file: public_member_api_docs, sort_constructors_first
import "dart:async";

import "package:collection/collection.dart";
import "package:ente_components/ente_components.dart";
import "package:ente_components/hugeicons.dart";
import "package:ente_strings/ente_strings.dart";
import 'package:material_ui/material_ui.dart';
import "package:photos/core/event_bus.dart";
import "package:photos/events/backup_updated_event.dart";
import "package:photos/events/file_uploaded_event.dart";
import "package:photos/models/backup/backup_item.dart";
import "package:photos/models/backup/backup_item_status.dart";
import "package:photos/models/file/extensions/file_props.dart";
import "package:photos/models/file/file.dart";
import "package:photos/module/upload/service/file_uploader.dart";
import "package:photos/services/search_service.dart";
import "package:photos/ui/settings/backup/backup_item_card.dart";

class BackupStatusScreen extends StatefulWidget {
  const BackupStatusScreen({super.key});

  @override
  State<BackupStatusScreen> createState() => _BackupStatusScreenState();
}

class _BackupStatusScreenState extends State<BackupStatusScreen> {
  final _items = <String, ValueNotifier<BackupItem>>{};
  final List<BackupItem> _uploadedItems = [];
  StreamSubscription? _fileUploadedSubscription;
  StreamSubscription? _backupUpdatedSubscription;

  @override
  void initState() {
    super.initState();

    FileUploader.instance.allBackups.forEach(_updateItem);
    checkBackupUpdatedEvent();
    _loadUploadedItems();
  }

  Future<void> _loadUploadedItems() async {
    final files = (await SearchService.instance.getAllFilesForSearch())
        .where((e) => e.uploadedFileID != null && e.isOwner)
        .sorted((a, b) => a.uploadedFileID!.compareTo(b.uploadedFileID!));
    if (!mounted) return;

    for (final file in files) {
      _addUploadedItem(file);
    }
    _fileUploadedSubscription = Bus.instance.on<FileUploadedEvent>().listen((
      event,
    ) {
      _addUploadedItem(event.file);
      safeSetState();
    });
    safeSetState();
  }

  void _addUploadedItem(EnteFile file) {
    _uploadedItems.add(
      BackupItem(
        status: BackupItemStatus.uploaded,
        file: file,
        collectionID: file.collectionID ?? 0,
      ),
    );
  }

  void checkBackupUpdatedEvent() {
    _backupUpdatedSubscription = Bus.instance.on<BackupUpdatedEvent>().listen((
      event,
    ) {
      var isListChanged = false;
      for (final localID in event.removedLocalIDs) {
        isListChanged |= _items.remove(localID) != null;
      }
      for (final MapEntry(key: localID, value: item) in event.upserts.entries) {
        isListChanged |= _updateItem(localID, item);
      }
      if (isListChanged) {
        safeSetState();
      }
    });
  }

  /// Returns whether the list has to be sorted again. After a progress update,
  /// only the item's card is rebuilt.
  bool _updateItem(String localID, BackupItem item) {
    final notifier = _items[localID];
    if (notifier == null) {
      _items[localID] = ValueNotifier(item);
      return true;
    }
    final isStatusChanged = notifier.value.status != item.status;
    notifier.value = item;
    return isStatusChanged;
  }

  void safeSetState() {
    if (mounted) {
      setState(() {});
    }
  }

  @override
  void dispose() {
    _fileUploadedSubscription?.cancel();
    _backupUpdatedSubscription?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final queue = [
      for (final status in BackupItemStatus.values)
        if (status != BackupItemStatus.uploaded)
          ..._items.entries.where(
            (entry) => entry.value.value.status == status,
          ),
    ];
    final queueIndices = {
      for (var index = 0; index < queue.length; index++)
        queue[index].key: index,
    };
    final itemCount = queue.length + _uploadedItems.length;

    return Scaffold(
      backgroundColor: context.componentColors.backgroundBase,
      body: AppBarComponent(
        title: context.strings.backupStatus,
        slivers: [
          if (itemCount == 0)
            const SliverFillRemaining(
              hasScrollBody: false,
              child: _EmptyBackupStatus(),
            )
          else
            SliverPadding(
              padding: const EdgeInsets.symmetric(horizontal: Spacing.lg),
              sliver: SliverList.builder(
                findChildIndexCallback: (key) {
                  if (key is ValueKey<String>) {
                    return queueIndices[key.value];
                  }
                  if (key is ValueKey<int>) {
                    return itemCount - 1 - key.value;
                  }
                  return null;
                },
                itemBuilder: (context, index) {
                  if (index < queue.length) {
                    final entry = queue[index];
                    return ValueListenableBuilder(
                      key: ValueKey(entry.key),
                      valueListenable: entry.value,
                      builder: (_, item, _) => BackupItemCard(item: item),
                    );
                  }
                  final historyIndex = itemCount - 1 - index;
                  return BackupItemCard(
                    item: _uploadedItems[historyIndex],
                    key: ValueKey(historyIndex),
                  );
                },
                itemCount: itemCount,
              ),
            ),
        ],
      ),
    );
  }
}

class _EmptyBackupStatus extends StatelessWidget {
  const _EmptyBackupStatus();

  @override
  Widget build(BuildContext context) {
    final colors = context.componentColors;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 60, vertical: Spacing.md),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          HugeIcon(
            icon: HugeIcons.strokeRoundedCloudUpload,
            color: colors.textLight,
            size: IconSizes.medium,
          ),
          const SizedBox(height: Spacing.lg),
          Text(
            context.strings.backupStatusDescription,
            textAlign: TextAlign.center,
            style: TextStyles.large.copyWith(color: colors.textLight),
          ),
          const SizedBox(height: 48),
        ],
      ),
    );
  }
}
