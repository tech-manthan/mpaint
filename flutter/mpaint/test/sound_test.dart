import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

Uint8List wav({int rate = 8000, int channels = 1, int bits = 16, double seconds = 1, int format = 1}) {
  final frames = (rate * seconds).round();
  final step = bits ~/ 8;
  final data = ByteData(frames * channels * step);
  for (var f = 0; f < frames; f++) {
    // Silent first half, then a loud 440 Hz tone.
    final v = f < frames ~/ 2 ? 0.0 : 0.8 * math.sin(2 * math.pi * 440 * f / rate);
    for (var c = 0; c < channels; c++) {
      final o = (f * channels + c) * step;
      switch ((format, bits)) {
        case (3, _):
          data.setFloat32(o, v, Endian.little);
        case (_, 8):
          data.setUint8(o, (v * 127 + 128).round());
        case (_, 16):
          data.setInt16(o, (v * 32767).round(), Endian.little);
        case (_, 24):
          final x = (v * 8388607).round();
          data.setUint8(o, x & 0xFF);
          data.setUint8(o + 1, (x >> 8) & 0xFF);
          data.setInt8(o + 2, x >> 16);
        default:
          data.setInt32(o, (v * 2147483647).round(), Endian.little);
      }
    }
  }
  final b = BytesBuilder();
  void str(String s) => b.add(s.codeUnits);
  void u32(int v) => b.add((ByteData(4)..setUint32(0, v, Endian.little)).buffer.asUint8List());
  void u16(int v) => b.add((ByteData(2)..setUint16(0, v, Endian.little)).buffer.asUint8List());
  str('RIFF');
  u32(36 + data.lengthInBytes);
  str('WAVE');
  str('fmt ');
  u32(16);
  u16(format);
  u16(channels);
  u32(rate);
  u32(rate * channels * step);
  u16(channels * step);
  u16(bits);
  str('data');
  u32(data.lengthInBytes);
  b.add(data.buffer.asUint8List());
  return b.toBytes();
}

void main() {
  test('reads the length and loudness of WAV files', () {
    for (final (bits, format) in [(8, 1), (16, 1), (24, 1), (32, 1), (32, 3)]) {
      final info = MPaintSound.readWav(wav(bits: bits, format: format, channels: 2, seconds: 2), buckets: 100);
      expect(info, isNotNull, reason: '$bits bit');
      expect(info!.duration, const Duration(seconds: 2));
      expect(info.peaks.length, 100);
      expect(info.peaks.take(45).every((p) => p < 0.02), isTrue, reason: 'quiet first half, $bits bit');
      expect(info.peaks.skip(55).every((p) => p > 0.6 && p <= 1), isTrue, reason: 'loud second half, $bits bit');
    }
    expect(MPaintSound.readWav(Uint8List.fromList('not a wav file at all'.codeUnits)), isNull);
    final cut = wav();
    expect(MPaintSound.readWav(Uint8List.sublistView(cut, 0, 30)), isNull);
  });
}
