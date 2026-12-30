import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import 'engine.dart' show MPaintException;
import 'native.dart';

/// How a picture may print, from [MPaintPrinter.proof].
class MPaintPrintLook {
  const MPaintPrintLook(this.rgba, this.outside, this.outsideShare);

  /// The picture as it may print: straight RGBA, same size as given.
  final Uint8List rgba;

  /// One byte per pixel: 255 where print can't show the colour as it is.
  final Uint8List outside;

  /// Part of the visible pixels (0 to 1) whose colour print can't show.
  final double outsideShare;
}

/// Ink amounts for one colour, from [MPaintPrinter.inkOf].
class MPaintInk {
  const MPaintInk(this.cyan, this.magenta, this.yellow, this.black, {required this.outside});

  /// 0 to 1 each.
  final double cyan, magenta, yellow, black;

  /// Print can't show this colour as it looks on screen.
  final bool outside;

  /// Like "C 12 M 80 Y 64 K 3".
  @override
  String toString() =>
      'C ${(cyan * 100).round()} M ${(magenta * 100).round()} '
      'Y ${(yellow * 100).round()} K ${(black * 100).round()}';
}

/// A CMYK printer: previews how pictures print and makes CMYK TIFFs for
/// print shops. [load] with no profile uses the built-in coated-paper press
/// profile; give it a printer's `.icc` or `.icm` file for exact colours.
/// Call [dispose] when done.
class MPaintPrinter {
  MPaintPrinter._(this._address, this.name, {required this.builtIn});

  int _address;
  final String name;

  /// Uses the built-in profile rather than one given to [load].
  final bool builtIn;

  Pointer<Void> get _ptr {
    if (_address == 0) throw StateError('MPaintPrinter used after dispose');
    return Pointer<Void>.fromAddress(_address);
  }

  /// Reads a CMYK printer profile, or the built-in one when [icc] is null.
  /// Throws [MPaintException] with a plain reason when it can't be used.
  static Future<MPaintPrinter> load([Uint8List? icc]) async {
    final (address, name) = await Isolate.run(() {
      final n = Native.instance;
      final len = icc?.length ?? 0;
      final data = calloc<Uint8>(len == 0 ? 1 : len);
      try {
        if (icc != null) data.asTypedList(len).setAll(0, icc);
        final p = n.printProofNew(icc == null ? nullptr : data, len);
        if (p == nullptr) throw MPaintException(n.error);
        return (p.address, n.readString((b, l) => n.printProofName(p, b, l)));
      } finally {
        calloc.free(data);
      }
    });
    return MPaintPrinter._(address, name, builtIn: icc == null);
  }

  /// Ink amounts for an sRGB colour (0xRRGGBB; alpha ignored).
  MPaintInk inkOf(int rgb) {
    final n = Native.instance;
    final out = calloc<Float>(4);
    try {
      final r = n.printProofCmyk(_ptr, rgb & 0xFFFFFF, out);
      if (r < 0) throw MPaintException(n.error);
      return MPaintInk(out[0], out[1], out[2], out[3], outside: r == 1);
    } finally {
      calloc.free(out);
    }
  }

  /// How straight RGBA pixels may print. Runs off the UI thread.
  Future<MPaintPrintLook> proof(Uint8List rgba) {
    final address = _ptr.address;
    return Isolate.run(() {
      final n = Native.instance;
      final len = rgba.length;
      final src = calloc<Uint8>(len == 0 ? 1 : len), out = calloc<Uint8>(len == 0 ? 1 : len);
      final off = calloc<Uint8>(len ~/ 4 == 0 ? 1 : len ~/ 4);
      try {
        src.asTypedList(len).setAll(0, rgba);
        final share = n.printProofApply(Pointer.fromAddress(address), src, len, out, off);
        if (share < 0) throw MPaintException(n.error);
        return MPaintPrintLook(
          Uint8List.fromList(out.asTypedList(len)),
          Uint8List.fromList(off.asTypedList(len ~/ 4)),
          share,
        );
      } finally {
        calloc
          ..free(src)
          ..free(out)
          ..free(off);
      }
    });
  }

  /// A CMYK TIFF of straight RGBA pixels laid on white paper, at [dpi],
  /// with the profile inside so print shops know the colours. Runs off the
  /// UI thread.
  Future<Uint8List> cmykTiff(Uint8List rgba, int width, int height, {int dpi = 300}) {
    final address = _ptr.address;
    return Isolate.run(() {
      final n = Native.instance;
      final p = Pointer<Void>.fromAddress(address);
      final src = calloc<Uint8>(rgba.length);
      try {
        src.asTypedList(rgba.length).setAll(0, rgba);
        final size = n.printProofTiff(p, src, width, height, dpi, nullptr, 0);
        if (size == 0) throw MPaintException(n.error);
        final out = calloc<Uint8>(size);
        try {
          if (n.printProofTiff(p, src, width, height, dpi, out, size) != size) throw MPaintException(n.error);
          return Uint8List.fromList(out.asTypedList(size));
        } finally {
          calloc.free(out);
        }
      } finally {
        calloc.free(src);
      }
    });
  }

  void dispose() {
    if (_address == 0) return;
    Native.instance.printProofFree(Pointer.fromAddress(_address));
    _address = 0;
  }
}
