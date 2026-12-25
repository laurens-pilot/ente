import "dart:convert";
import "dart:io";

import "package:dio/dio.dart";
import "package:flutter/services.dart";
import "package:flutter_test/flutter_test.dart";
import "package:http2/http2.dart";
import "package:http2/multiprotocol_server.dart";
import "package:package_info_plus/package_info_plus.dart";
import "package:photos/core/network/api_response.dart";
import "package:photos/core/network/network.dart";
import "package:photos/gateways/collections/collection_share_gateway.dart";
import "package:photos/gateways/collections/collections_gateway.dart";
import "package:shared_preferences/shared_preferences.dart";

typedef _Request = ({
  String protocol,
  String? acceptEncoding,
  String? accessToken,
});

void main() {
  final messenger =
      TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  const userAgentChannel = MethodChannel("ua_client_hints");
  late MultiProtocolHttpServer server;
  late CollectionsGateway gateway;
  final requests = <_Request>[];
  late void Function(HttpRequest) onHttp1;

  setUpAll(() async {
    // The test binding replaces HttpClient with one that never connects.
    HttpOverrides.global = null;
    SecurityContext.defaultContext.setTrustedCertificatesBytes(
      utf8.encode(_certificate),
    );
    messenger.setMockMethodCallHandler(
      userAgentChannel,
      (_) async => <String, String>{"appName": "Photos", "version": "1"},
    );
  });

  tearDownAll(() => messenger.setMockMethodCallHandler(userAgentChannel, null));

  setUp(() async {
    requests.clear();
    onHttp1 = (request) {
      final since = request.uri.queryParameters["sinceTime"];
      request.response
        ..headers.contentType = ContentType.json
        ..headers.set(HttpHeaders.contentEncodingHeader, "gzip")
        ..add(gzip.encode(_page(hasMore: since != "30")))
        ..close();
    };
    server = await MultiProtocolHttpServer.bind(
      "localhost",
      0,
      SecurityContext()
        ..useCertificateChainBytes(utf8.encode(_certificate))
        ..usePrivateKeyBytes(utf8.encode(_privateKey)),
    );
    server.startServing(
      (request) {
        requests.add((
          protocol: "HTTP/1.1",
          acceptEncoding: request.headers.value(
            HttpHeaders.acceptEncodingHeader,
          ),
          accessToken: request.headers.value("X-Auth-Access-Token"),
        ));
        onHttp1(request);
      },
      (stream) => stream.incomingMessages.listen((message) {
        if (message is! HeadersStreamMessage) return;
        final headers = {
          for (final header in message.headers)
            ascii.decode(header.name): ascii.decode(header.value),
        };
        requests.add((
          protocol: "HTTP/2",
          acceptEncoding: headers[HttpHeaders.acceptEncodingHeader],
          accessToken: headers["x-auth-access-token"],
        ));
        stream.outgoingMessages
          ..add(
            HeadersStreamMessage([
              Header.ascii(":status", "200"),
              Header.ascii("content-type", "application/json"),
            ]),
          )
          ..add(DataStreamMessage(_page(hasMore: false, files: 1)))
          ..close();
      }),
    );
    SharedPreferences.setMockInitialValues({
      "endpoint": "https://localhost:${server.port}",
    });
    await NetworkClient.instance.init(
      PackageInfo(
        appName: "Photos",
        packageName: "photos",
        version: "1.0.0",
        buildNumber: "1",
      ),
      await SharedPreferences.getInstance(),
    );
    gateway = CollectionsGateway(NetworkClient.instance.enteDio);
  });

  tearDown(() async {
    NetworkClient.instance.enteDio.close(force: true);
    await server.close(force: true);
  });

  List<String> protocols() => [for (final r in requests) r.protocol];

  test("all pages of a first diff avoid the HTTP/2 window", () async {
    for (final since in [0, 10, 20, 30]) {
      final page = await gateway.getDiff(collectionID: 1, sinceTime: since);
      expect(page["diff"], hasLength(_filesPerPage));
      expect(page["hasMore"], since != 30);
    }

    expect(protocols(), List.filled(4, "HTTP/1.1"));
    expect(requests.map((r) => r.acceptEncoding), everyElement("gzip"));
  });

  test("a public album avoids it too and keeps its headers", () async {
    final page = await CollectionShareGateway(
      NetworkClient.instance.enteDio,
    ).getPublicDiff(headers: {"X-Auth-Access-Token": "link"}, sinceTime: 0);

    expect(page["diff"], hasLength(_filesPerPage));
    expect(protocols(), ["HTTP/1.1"]);
    expect(requests.single.accessToken, "link");
  });

  test("small diffs stay on the shared HTTP/2 connection", () async {
    await gateway.getDiff(collectionID: 1, sinceTime: 40);
    await gateway.getDiff(collectionID: 2, sinceTime: 40);
    expect(protocols(), ["HTTP/2", "HTTP/2"]);

    // Once an album has caught up, its next diff is a small one again.
    await gateway.getDiff(collectionID: 3, sinceTime: 30);
    await gateway.getDiff(collectionID: 3, sinceTime: 0);
    await gateway.getDiff(collectionID: 3, sinceTime: 30);
    await gateway.getDiff(collectionID: 3, sinceTime: 40);
    expect(protocols().skip(2), ["HTTP/2", "HTTP/1.1", "HTTP/1.1", "HTTP/2"]);
  });

  test("a first diff reports errors like other requests", () async {
    Future<Map<String, dynamic>> firstDiff() =>
        gateway.getDiff(collectionID: 1, sinceTime: 0);

    onHttp1 = (request) => request.response
      ..statusCode = HttpStatus.unauthorized
      ..headers.contentType = ContentType.json
      ..write('{"code":"SESSION_EXPIRED"}')
      ..close();
    await expectLater(
      firstDiff(),
      throwsA(
        isA<DioException>()
            .having((e) => e.response?.statusCode, "status", 401)
            .having((e) => e.response?.data["code"], "code", "SESSION_EXPIRED"),
      ),
    );

    onHttp1 = (request) => request.response
      ..statusCode = HttpStatus.badGateway
      ..headers.contentType = ContentType.html
      ..write("<html></html>")
      ..close();
    await expectLater(
      firstDiff(),
      throwsA(isA<UnexpectedApiResponseException>()),
    );

    // Sync treats this type as "waiting for network" and tries again later.
    onHttp1 = (request) async {
      final socket = await request.response.detachSocket(writeHeaders: false);
      socket.write(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n"
        "content-length: 1000\r\n\r\n{",
      );
      await socket.flush();
      socket.destroy();
    };
    await expectLater(
      firstDiff(),
      throwsA(
        isA<DioException>().having(
          (e) => e.type,
          "type",
          DioExceptionType.unknown,
        ),
      ),
    );
  });
}

const _filesPerPage = 2500;

Uint8List _page({required bool hasMore, int files = _filesPerPage}) =>
    utf8.encode(
      jsonEncode({
        "diff": [
          for (var i = 0; i < files; i++) {"id": i, "updationTime": i},
        ],
        "hasMore": hasMore,
      }),
    );

// Self-signed for localhost and used only here:
// openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
//   -days 36500 -subj /CN=localhost -addext subjectAltName=DNS:localhost
const _certificate = """
-----BEGIN CERTIFICATE-----
MIIBlTCCATugAwIBAgIUI1grM+4GUW+uhnzcoRWdpM3xsL8wCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTIyNTE4MzgzNVoYDzIxMjYxMjAx
MTgzODM1WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAATtkX0Akeo3xGI40epCvNgoRPd5idveJiVJQZdoEpG9OBWCV3dvH5mT
3QOIk9xBcuuufw1W/dy3usFQSo4cVDe1o2kwZzAdBgNVHQ4EFgQUAaHtcN0kccpW
IToMFggmaWB3ZoUwHwYDVR0jBBgwFoAUAaHtcN0kccpWIToMFggmaWB3ZoUwDwYD
VR0TAQH/BAUwAwEB/zAUBgNVHREEDTALgglsb2NhbGhvc3QwCgYIKoZIzj0EAwID
SAAwRQIgRLoiJB8YaJaOZq0bEk3QjV4E8fw/ib860KCvYNHmdYQCIQCzPgYDogD7
Fy7V3JLTi3KjcTGFOPqibVgLLgeuezixSA==
-----END CERTIFICATE-----
""";
const _privateKey = """
-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgFS+PMtNjlJiSl5Wt
l1xjrV2Hr4V8d01UsAynufbLHgehRANCAATtkX0Akeo3xGI40epCvNgoRPd5idve
JiVJQZdoEpG9OBWCV3dvH5mT3QOIk9xBcuuufw1W/dy3usFQSo4cVDe1
-----END PRIVATE KEY-----
""";
