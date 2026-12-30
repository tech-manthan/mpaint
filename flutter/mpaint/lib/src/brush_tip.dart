import 'dart:convert';
import 'dart:ffi';
import 'dart:io' show ZLibCodec;
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'engine.dart' show MPaintException;
import 'native.dart';

/// A picture brush tip: how much paint each texel lays down, 0 to 255, row
/// by row, at most [maxSide] on a side. Give it to
/// [MPaintCanvas.setBrushTip]. Its square fits just inside the brush's
/// round size.
class MPaintBrushTip {
  MPaintBrushTip(this.width, this.height, this.alpha)
    : assert(width > 0 && height > 0 && width <= maxSide && height <= maxSide),
      assert(alpha.length == width * height);

  static const maxSide = 512;
  final int width, height;
  final Uint8List alpha;

  /// A small JSON-safe form, compressed, for saving with a brush.
  Map<String, Object> toJson() => {'w': width, 'h': height, 'a': base64Encode(ZLibCodec(level: 9).encode(alpha))};

  static MPaintBrushTip? fromJson(Object? j) {
    if (j is! Map) return null;
    final w = j['w'], h = j['h'], a = j['a'];
    if (w is! int || h is! int || a is! String) return null;
    if (w <= 0 || h <= 0 || w > maxSide || h > maxSide) return null;
    try {
      final bytes = Uint8List.fromList(ZLibCodec().decode(base64Decode(a)));
      return bytes.length == w * h ? MPaintBrushTip(w, h, bytes) : null;
    } on FormatException {
      return null;
    }
  }

  /// A round soft dot, square, for a starting point.
  factory MPaintBrushTip.soft(int side) {
    final a = Uint8List(side * side);
    final c = (side - 1) / 2;
    for (var y = 0; y < side; y++) {
      for (var x = 0; x < side; x++) {
        final d = ((x - c) * (x - c) + (y - c) * (y - c)) / (c * c);
        a[y * side + x] = d >= 1 ? 0 : (255 * (1 - d) * (1 - d)).round();
      }
    }
    return MPaintBrushTip(side, side, a);
  }

  @override
  bool operator ==(Object other) =>
      other is MPaintBrushTip && other.width == width && other.height == height && _same(other.alpha, alpha);

  static bool _same(Uint8List a, Uint8List b) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  @override
  int get hashCode => Object.hash(width, height, alpha.length, alpha.isEmpty ? 0 : alpha[alpha.length ~/ 2]);
}

/// A brush tip read from another app's brush file or a picture.
class MPaintImportedBrush {
  const MPaintImportedBrush(this.name, this.tip, this.spacing);

  /// The brush's own name, or empty when the file has none.
  final String name;
  final MPaintBrushTip tip;

  /// Distance between dabs as a fraction of the size, when the file says.
  final double? spacing;
}

/// Reads brush tips from Photoshop `.abr`, Procreate `.brush` and
/// `.brushset` files, and PNG or JPEG pictures (where see-through parts or
/// dark marks are the tip). Runs on a background isolate. Throws
/// [MPaintException] when the file holds no tips.
abstract final class MPaintBrushImport {
  static Future<List<MPaintImportedBrush>> read(Uint8List bytes) => Isolate.run(() {
    final n = Native.instance;
    final data = calloc<Uint8>(bytes.isEmpty ? 1 : bytes.length);
    try {
      data.asTypedList(bytes.length).setAll(0, bytes);
      final size = n.importBrushes(data, bytes.length, nullptr, 0);
      if (size == 0) throw MPaintException(n.error);
      final out = calloc<Uint8>(size);
      try {
        if (n.importBrushes(data, bytes.length, out, size) != size) throw MPaintException(n.error);
        return _parse(Uint8List.fromList(out.asTypedList(size)));
      } finally {
        calloc.free(out);
      }
    } finally {
      calloc.free(data);
    }
  });

  static List<MPaintImportedBrush> _parse(Uint8List b) {
    final d = ByteData.sublistView(b);
    var at = 0;
    final count = d.getUint32(at, Endian.little);
    at += 4;
    final out = <MPaintImportedBrush>[];
    for (var i = 0; i < count && at < b.length; i++) {
      final nl = d.getUint32(at, Endian.little);
      at += 4;
      final name = utf8.decode(b.sublist(at, at + nl), allowMalformed: true);
      at += nl;
      final spacing = d.getFloat32(at, Endian.little);
      final w = d.getUint32(at + 4, Endian.little), h = d.getUint32(at + 8, Endian.little);
      at += 12;
      final alpha = Uint8List.fromList(b.sublist(at, at + w * h));
      at += w * h;
      out.add(MPaintImportedBrush(name, MPaintBrushTip(w, h, alpha), spacing < 0 ? null : spacing));
    }
    return out;
  }
}
