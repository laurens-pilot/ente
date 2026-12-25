import "package:flutter_test/flutter_test.dart";
import "package:photos/models/memory_lane/capture_times.dart";
import "package:photos/services/memory_lane/memory_lane_inputs.dart";

void main() {
  const faces = {
    "1_10_20_30_40": 1000,
    "2_10_20_30_40": 2000,
    "3_1_2_3_4": null,
  };

  String? fingerprint(
    Iterable<MapEntry<String, int?>> faces, {
    int logicVersion = 5,
    int? minCreationTimeMicros,
  }) {
    final inputs = MemoryLaneInputs(
      logicVersion: logicVersion,
      minCreationTimeMicros: minCreationTimeMicros,
    );
    for (final face in faces) {
      inputs.add(face.key, face.value);
    }
    return inputs.fingerprint;
  }

  // Fingerprints are stored on the device and compared by later app versions.
  test("fingerprints do not depend on the Dart version", () {
    expect(fingerprint(faces.entries), "5:null:3:8402560571540117492");
  });

  test("the order of the faces does not matter", () {
    expect(
      fingerprint(faces.entries.toList().reversed),
      fingerprint(faces.entries),
    );
  });

  test("every input changes the fingerprint", () {
    final variants = {
      fingerprint(faces.entries),
      fingerprint(faces.entries, logicVersion: 6),
      fingerprint(faces.entries, minCreationTimeMicros: 1),
      fingerprint(faces.entries.skip(1)),
      fingerprint({...faces, "4_1_2_3_4": null}.entries),
      fingerprint({...faces, "1_10_20_30_40": 1001}.entries),
      fingerprint({...faces, "1_10_20_30_40": null}.entries),
      fingerprint({...faces, "3_1_2_3_4": 0}.entries),
      fingerprint(
        {...faces, "1_10_20_30_40": 2000, "2_10_20_30_40": 1000}.entries,
      ),
      fingerprint(const []),
    };
    expect(variants, hasLength(10));
  });

  test("no fingerprint if equal inputs do not mean an equal timeline", () {
    final incomplete = MemoryLaneInputs(logicVersion: 5)..add("1_1_2_3_4", 1);
    expect(incomplete.fingerprint, isNotNull);
    incomplete.isComplete = false;
    expect(incomplete.fingerprint, isNull);

    final manyWithoutDetails = MemoryLaneInputs(logicVersion: 5);
    manyWithoutDetails.facesWithoutDetails.addAll([
      for (var i = 0; i < 50; i++) "${i}_1_2_3_4",
    ]);
    expect(manyWithoutDetails.fingerprint, isNotNull);
    manyWithoutDetails.facesWithoutDetails.add("50_1_2_3_4");
    expect(manyWithoutDetails.fingerprint, isNull);
  });

  test("capture times are found by file ID", () {
    final times = CaptureTimes({30: 3, 10: 1, 20: -2});
    expect(
      [
        for (final id in [5, 10, 15, 20, 30, 35]) times[id],
      ],
      [null, 1, null, -2, 3, null],
    );
    expect(CaptureTimes({})[1], isNull);
  });
}
