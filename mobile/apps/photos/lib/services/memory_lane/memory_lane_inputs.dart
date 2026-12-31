class MemoryLaneInputs {
  static const _maxFacesWithoutDetails = 50;
  static const _notUsable = -0x8000000000000000;

  final int _logicVersion;
  final int? _minCreationTimeMicros;
  int _faceCount = 0;
  int _faceHashes = 0;

  bool isComplete = true;

  final List<String> facesWithoutDetails = [];

  MemoryLaneInputs({required int logicVersion, int? minCreationTimeMicros})
    : _logicVersion = logicVersion,
      _minCreationTimeMicros = minCreationTimeMicros;

  void add(String faceId, int? captureTime) {
    _faceCount++;
    _faceHashes += _mix(_hash(faceId) ^ (captureTime ?? _notUsable));
  }

  String? get fingerprint =>
      isComplete && facesWithoutDetails.length <= _maxFacesWithoutDetails
      ? "$_logicVersion:$_minCreationTimeMicros:$_faceCount:$_faceHashes"
      : null;

  static int _hash(String value) {
    var hash = 0xcbf29ce484222325;
    for (var i = 0; i < value.length; i++) {
      hash = (hash ^ value.codeUnitAt(i)) * 0x100000001b3;
    }
    return _mix(hash);
  }

  static int _mix(int value) {
    var hash = (value ^ (value >>> 33)) * 0xff51afd7ed558ccd;
    hash = (hash ^ (hash >>> 33)) * 0xc4ceb9fe1a85ec53;
    return hash ^ (hash >>> 33);
  }
}
