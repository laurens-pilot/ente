import "dart:async";

import "package:flutter/rendering.dart" show ScrollDirection;
import "package:flutter/widgets.dart";

class LiteRtInteraction {
  LiteRtInteraction(this._onChanged);

  static const _idleDelay = Duration(milliseconds: 500);

  final void Function(bool) _onChanged;
  final _clock = Stopwatch()..start();
  bool _enabled = false;
  bool _foreground = false;
  int? _lastInputAt;
  Timer? _idleTimer;

  void setEnabled(bool enabled) {
    if (_enabled == enabled) return;
    _enabled = enabled;
    if (!enabled) {
      _clear();
      return;
    }
    _checkIdle();
  }

  void setForeground(bool foreground) {
    _foreground = foreground;
    if (!foreground) {
      _lastInputAt = null;
      _clear();
    }
  }

  void onPointerInput(PointerEvent event) {
    if (!event.synthesized && _foreground) _recordInput();
  }

  bool onScrollUpdate(ScrollUpdateNotification notification) {
    final context = notification.context;
    if (_enabled && _foreground && context != null) {
      final direction = Scrollable.maybeOf(
        context,
      )?.position.userScrollDirection;
      if (direction == ScrollDirection.forward ||
          direction == ScrollDirection.reverse) {
        _recordInput();
      }
    }
    return false;
  }

  void _recordInput() {
    _lastInputAt = _clock.elapsedMicroseconds;
    if (_enabled && _idleTimer == null) _checkIdle();
  }

  void _checkIdle() {
    final lastInputAt = _lastInputAt;
    if (lastInputAt == null) return;
    final remaining =
        _idleDelay.inMicroseconds - (_clock.elapsedMicroseconds - lastInputAt);
    if (remaining <= 0) {
      _clear();
      return;
    }
    final starting = _idleTimer == null;
    _idleTimer = Timer(Duration(microseconds: remaining), _checkIdle);
    if (starting) _onChanged(true);
  }

  void _clear() {
    final timer = _idleTimer;
    if (timer == null) return;
    timer.cancel();
    _idleTimer = null;
    _onChanged(false);
  }
}
