/// Collects what a timeline is calculated from, to tell on a later launch
/// whether calculating it again could give a different result.
class MemoryLaneInputs {
  static const _maxFacesWithoutDetails = 50;
  static const _notUsable = -0x8000000000000000;

  final int _logicVersion;
  final int? _minCreationTimeMicros;
  int _faceCount = 0;
  int _faceHashes = 0;

  /// False if the timeline depends on something that [add] does not cover.
  bool isComplete = true;

  /// Faces of synced people can be known before their detection results are.
  final List<String> facesWithoutDetails = [];

  MemoryLaneInputs({required int logicVersion, int? minCreationTimeMicros})
    : _logicVersion = logicVersion,
      _minCreationTimeMicros = minCreationTimeMicros;

  /// [captureTime] is null for a photo that the timeline leaves out.
  void add(String faceId, int? captureTime) {
    _faceCount++;
    // The database returns faces in any order, so the hashes are summed.
    _faceHashes += _mix(_hash(faceId) ^ (captureTime ?? _notUsable));
  }

  /// Equal for equal inputs, also after an app update. Null if equal inputs
  /// would not guarantee an equal timeline.
  String? get fingerprint =>
      isComplete && facesWithoutDetails.length <= _maxFacesWithoutDetails
      ? "$_logicVersion:$_minCreationTimeMicros:$_faceCount:$_faceHashes"
      : null;

  // FNV-1a. Not String.hashCode, which can change with the Dart version.
  static int _hash(String value) {
    var hash = 0xcbf29ce484222325;
    for (var i = 0; i < value.length; i++) {
      hash = (hash ^ value.codeUnitAt(i)) * 0x100000001b3;
    }
    return _mix(hash);
  }

  // The finalizer of MurmurHash3.
  static int _mix(int value) {
    var hash = (value ^ (value >>> 33)) * 0xff51afd7ed558ccd;
    hash = (hash ^ (hash >>> 33)) * 0xc4ceb9fe1a85ec53;
    return hash ^ (hash >>> 33);
  }
}
