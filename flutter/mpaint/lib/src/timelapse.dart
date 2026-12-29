import 'dart:io';

import 'package:flutter/services.dart';

/// Turning a timelapse's frames into a video. Record frames with
/// [MPaintCanvas.startTimelapse]; list them with
/// [MPaintCanvas.timelapseFrames].
abstract final class MPaintTimelapse {
  static const _channel = MethodChannel('dev.mpaint/mpaint');

  /// Whether [encodeVideo] works here: Android, iOS and macOS, with the
  /// system's own H.264 encoder.
  static bool get canEncodeVideo => Platform.isAndroid || Platform.isIOS || Platform.isMacOS;

  /// At most `seconds * fps` of [frames], spread evenly and always keeping
  /// the first and the last, so a long drawing still makes a short video.
  static List<T> pickFrames<T>(List<T> frames, {double seconds = 20, int fps = 30}) {
    final most = (seconds * fps).floor().clamp(2, 1 << 20);
    if (frames.length <= most) return List.of(frames);
    final step = (frames.length - 1) / (most - 1);
    return [for (var i = 0; i < most; i++) frames[(i * step).round().clamp(0, frames.length - 1)]];
  }

  /// Writes [frames] (JPEG paths, oldest first) to [output] as an MP4 at
  /// [fps], holding the last frame for [holdLast] more frames so the
  /// finished picture stays on screen. With [audio], that sound from
  /// [audioStart] plays under it, cut to the video's length (a video whose
  /// sound couldn't be added is still kept). Returns whether it worked. Runs off
  /// the UI thread; a long timelapse takes some seconds.
  static Future<bool> encodeVideo({
    required List<String> frames,
    required String output,
    int fps = 30,
    int holdLast = 45,
    String? audio,
    Duration audioStart = Duration.zero,
  }) async {
    if (!canEncodeVideo || frames.isEmpty) return false;
    final ok = await _channel.invokeMethod<bool>('encodeTimelapse', {
      'frames': frames,
      'output': output,
      'fps': fps,
      'holdLast': holdLast,
      'audio': ?audio,
      'audioStartMs': audioStart.inMilliseconds,
    });
    return ok ?? false;
  }
}
