import "package:flutter/services.dart";
import "package:flutter_test/flutter_test.dart";
import "package:photo_manager/photo_manager.dart";
import "package:photos/core/configuration.dart";
import "package:photos/service_locator.dart";
import "package:photos/services/sync/local_sync_service.dart";
import "package:shared_preferences/shared_preferences.dart";

import "../../ui/account/accounts_test_support.dart";

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test("a failed sync does not block later ones", () async {
    await initializeAccountsTest(FakeAccountsClient());
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(
          const MethodChannel("com.fluttercandies/photo_manager"),
          (call) async => call.method == "getAssetPathList"
              ? throw PlatformException(code: "failed")
              : null,
        );
    await Configuration.instance.setUserID(1);
    await permissionService.onUpdatePermission(PermissionState.authorized);
    final service = LocalSyncService.instance;
    await service.init(await SharedPreferences.getInstance());

    final failing = service.sync();
    final joined = service.sync();
    await expectLater(failing, throwsA(isA<PlatformException>()));
    await joined.timeout(const Duration(seconds: 5));

    await expectLater(
      service.sync().timeout(const Duration(seconds: 5)),
      throwsA(isA<PlatformException>()),
    );
  });
}
