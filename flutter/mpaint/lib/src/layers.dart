/// Layer blend modes. Numbers match the engine and the file format and
/// never change.
enum MPaintBlendMode {
  normal,
  multiply,
  screen,
  overlay,
  darken,
  lighten,
  colorDodge,
  colorBurn,
  hardLight,
  softLight,
  difference,
  exclusion,
  hue,
  saturation,
  color,
  luminosity,
  add,
  subtract,
  divide,
  linearBurn,
  linearDodge,
  linearLight,
  vividLight,
  pinLight,
  hardMix,
  darkerColor,
  lighterColor;

  static MPaintBlendMode fromId(int id) => id >= 0 && id < values.length ? values[id] : normal;
}

/// One layer as the engine reports it.
class MPaintLayer {
  const MPaintLayer({
    required this.id,
    required this.opacity,
    required this.visible,
    required this.blend,
    required this.tiles,
    this.name = '',
    this.clipped = false,
    this.alphaLocked = false,
  });

  /// The layer's name, as the person typed it or a file gave it.
  final String name;

  /// Stable id; never changes when layers move.
  final int id;
  final double opacity;
  final bool visible;
  final MPaintBlendMode blend;

  /// Painted 256 by 256 tiles; 0 for an empty layer.
  final int tiles;

  /// A clipping mask: shown only where the nearest unclipped layer below
  /// has paint, and hidden when that layer is.
  final bool clipped;

  /// Strokes and fills change only paint that is already there.
  final bool alphaLocked;

  @override
  bool operator ==(Object other) =>
      other is MPaintLayer &&
      other.id == id &&
      other.opacity == opacity &&
      other.visible == visible &&
      other.blend == blend &&
      other.tiles == tiles &&
      other.name == name &&
      other.clipped == clipped &&
      other.alphaLocked == alphaLocked;

  @override
  int get hashCode => Object.hash(id, opacity, visible, blend, tiles, name, clipped, alphaLocked);
}
