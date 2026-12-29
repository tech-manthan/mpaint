import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/services.dart';

/// A sound's length and an outline of how loud it is along its length.
class MPaintSoundInfo {
  const MPaintSoundInfo({required this.duration, required this.peaks});

  final Duration duration;

  /// Loudness peaks from 0 to 1, evenly spread over [duration].
  final List<double> peaks;
}

/// Sound for an animation: playing it with the system's own player and
/// reading its length and loudness. Playing works on Android, iOS and
/// macOS; WAV files can be read anywhere.
abstract final class MPaintSound {
  static const _channel = MethodChannel('dev.mpaint/mpaint');

  /// Whether [play] works here.
  static bool get canPlay => Platform.isAndroid || Platform.isIOS || Platform.isMacOS;

  /// Starts playing [path] from [from]. Returns whether it started.
  static Future<bool> play(String path, {Duration from = Duration.zero}) async {
    if (!canPlay) return false;
    try {
      return await _channel.invokeMethod<bool>('playSound', {'path': path, 'startMs': from.inMilliseconds}) ?? false;
    } on PlatformException {
      return false;
    }
  }

  static Future<void> stop() async {
    if (!canPlay) return;
    try {
      await _channel.invokeMethod<bool>('stopSound');
    } on PlatformException {
      // Nothing was playing.
    }
  }

  /// The length and loudness outline of the sound at [path], or null if it
  /// can't be read here.
  static Future<MPaintSoundInfo?> info(String path, {int buckets = 400}) async {
    if (path.toLowerCase().endsWith('.wav')) {
      try {
        final wav = readWav(await File(path).readAsBytes(), buckets: buckets);
        if (wav != null) return wav;
      } on FileSystemException {
        return null;
      }
    }
    if (!canPlay) return null;
    try {
      final m = await _channel.invokeMapMethod<String, Object?>('soundInfo', {'path': path, 'buckets': buckets});
      final ms = m?['durationMs'], peaks = m?['peaks'];
      if (ms is! int || peaks is! List) return null;
      return MPaintSoundInfo(
        duration: Duration(milliseconds: ms),
        peaks: [for (final p in peaks) p is num ? p.toDouble().clamp(0.0, 1.0) : 0.0],
      );
    } on PlatformException {
      return null;
    }
  }

  /// Reads a WAV file's length and loudness: PCM of 8, 16, 24 or 32 bits,
  /// or 32-bit float. Null if it isn't one of those.
  static MPaintSoundInfo? readWav(Uint8List bytes, {int buckets = 400}) {
    final d = ByteData.sublistView(bytes);
    String tag(int at) => at + 4 <= bytes.length ? String.fromCharCodes(bytes.sublist(at, at + 4)) : '';
    if (tag(0) != 'RIFF' || tag(8) != 'WAVE') return null;
    var at = 12;
    int? format, channels, rate, bits;
    int? dataAt, dataLen;
    while (at + 8 <= bytes.length) {
      final id = tag(at), len = d.getUint32(at + 4, Endian.little);
      final body = at + 8;
      if (id == 'fmt ' && body + 16 <= bytes.length) {
        format = d.getUint16(body, Endian.little);
        channels = d.getUint16(body + 2, Endian.little);
        rate = d.getUint32(body + 4, Endian.little);
        bits = d.getUint16(body + 14, Endian.little);
        // WAVE_FORMAT_EXTENSIBLE keeps the real format further on.
        if (format == 0xFFFE && body + 26 <= bytes.length) format = d.getUint16(body + 24, Endian.little);
      } else if (id == 'data') {
        dataAt = body;
        dataLen = len.clamp(0, bytes.length - body);
        break;
      }
      at = body + len + (len & 1);
    }
    if (format == null || channels == null || rate == null || bits == null || dataAt == null || dataLen == null) {
      return null;
    }
    if (channels < 1 ||
        rate < 1 ||
        !(format == 1 && const [8, 16, 24, 32].contains(bits) || format == 3 && bits == 32)) {
      return null;
    }
    final step = bits ~/ 8;
    final frames = dataLen ~/ (step * channels);
    if (frames == 0) return null;
    final n = buckets.clamp(1, 4000);
    final peaks = List<double>.filled(n, 0);
    double sample(int i) {
      final o = dataAt! + i * step;
      return switch ((format, bits)) {
        (3, _) => d.getFloat32(o, Endian.little).abs(),
        (_, 8) => (d.getUint8(o) - 128).abs() / 128,
        (_, 16) => d.getInt16(o, Endian.little).abs() / 32768,
        (_, 24) => ((d.getUint8(o) | d.getUint8(o + 1) << 8 | d.getInt8(o + 2) << 16)).abs() / 8388608,
        _ => d.getInt32(o, Endian.little).abs() / 2147483648,
      };
    }

    for (var f = 0; f < frames; f++) {
      final b = (f * n ~/ frames).clamp(0, n - 1);
      for (var c = 0; c < channels; c++) {
        final v = sample(f * channels + c);
        if (v > peaks[b]) peaks[b] = v > 1 ? 1 : v;
      }
    }
    return MPaintSoundInfo(
      duration: Duration(microseconds: frames * 1000000 ~/ rate),
      peaks: peaks,
    );
  }
}
